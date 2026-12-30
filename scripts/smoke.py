#!/usr/bin/env python3
"""Exercise the release binary, replay synthetic UDP and mock the model locally.

Run from the repository root after building f1-engineer in release mode.
Uses the Python 3 standard library only. No game, mic, CLI or real keys needed.
"""
import csv
import http.client
import http.server
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import threading
import time


HOST = "127.0.0.1"
EXE = Path("target/release") / ("f1-engineer.exe" if os.name == "nt" else "f1-engineer")
KEYS = {name + "_api_key": "smoke-private-" + name for name in ("llm", "stt", "tts")}
API = "/api/v1/"
TOOLS = {"get_telemetry_summary", "get_hotlap_csv", "list_recorded_laps",
         "get_radio_requests", "reply_to_radio", "race_memory"}


def check(ok, message):
    if not ok:
        raise AssertionError(message)


def free_port(kind):
    with socket.socket(socket.AF_INET, kind) as sock:
        sock.bind((HOST, 0))
        return sock.getsockname()[1]


def replay(fmt, udp_port):
    """Start an online session, record one lap, and finish with a corrected P1."""
    cars, stride, participant = (22, 60, 57) if fmt == 2025 else (24, 59, 60)
    player = cars - 1  # Last slot exercises the season pack's 24-car layout.
    frame = 0

    def packet(kind, size):
        nonlocal frame
        frame += 1
        data = bytearray(size)
        struct.pack_into("<HBBBBBQfIIBB", data, 0, fmt, fmt % 100, 1, 0, 1, kind,
                         fmt * 100, float(frame), frame, frame, player, 255)
        return data

    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.connect((HOST, udp_port))
        session = packet(1, 753 if fmt == 2025 else 926)
        struct.pack_into("<BBBBHBB", session, 29, 0, 30, 22, 2, 5891, 15, 7)
        session[29 + 125] = 1  # network game
        sock.send(session)
        roster = packet(4, 30 + cars * participant)
        roster[29] = 2
        name = 30 + (7 if fmt == 2025 else 10)
        roster[name:name + 9] = b"HiddenTag"  # both privacy flags remain 0
        sock.send(roster)
        setup = packet(5, 29 + cars * 50 + 4)
        setup[29 + player * 50] = 19
        sock.send(setup)
        for lap in (1, 2):
            laps = packet(2, 29 + cars * 57 + 2)
            for slot, position in ((0, 1), (player, 2)):
                base = 29 + slot * 57
                struct.pack_into("<II", laps, base, 89000 if lap == 2 else 0, 12000)
                struct.pack_into("<f", laps, base + 20, 812.5)
                laps[base + 32:base + 34] = bytes((position, lap))
                laps[base + 44:base + 46] = bytes((4, 2))  # driving, active
            sock.send(laps)
            telemetry = packet(6, 29 + cars * stride + 3)
            struct.pack_into("<Hf", telemetry, 29 + player * stride, 247, 0.75)
            sock.send(telemetry)
        end = packet(3, 45)
        end[29:33] = b"SEND"
        sock.send(end)
        result = packet(8, 30 + cars * 46)
        result[29] = 2
        struct.pack_into("<7BId", result, 30 + player * 46,
                         1, 2, 2, 25, 0, 3, 2, 88000, 177.0)
        sock.send(result)


class MockModel(http.server.BaseHTTPRequestHandler):
    """A valid chat reply containing unsolicited controls that must stay inert."""
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        self.server.calls.append((self.path, self.headers.get("Authorization"), body))
        answer = {"radio_reply": "Hold pace.", "run_game_command": "Box",
                  "run_game_commands": ["tyre:wet", "Box"],
                  "pit_strategy_patch": {"brake_bias_pct": 61, "box_this_lap": True}}
        payload = json.dumps({"choices": [{"message": {
            "role": "assistant", "content": json.dumps(answer)}}]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


class Client:
    def __init__(self, process, port):
        self.process = process
        self.port = port
        self.origin = "http://%s:%d" % (HOST, port)

    def request(self, path, data=None, *, origin=None, expected=200, raw=False):
        headers = {"Content-Type": "application/json", "Connection": "close"}
        if origin:
            headers["Origin"] = origin
        conn = http.client.HTTPConnection(HOST, self.port, timeout=5)
        try:
            method = "GET" if data is None else "POST"
            body = None if data is None else json.dumps(data).encode()
            conn.request(method, path, body, headers)
            resp = conn.getresponse()
            text = resp.read().decode()
        finally:
            conn.close()
        check(not any(key in text for key in KEYS.values()), "API key leaked at " + path)
        check("HiddenTag" not in text, "Private player identity leaked at " + path)
        check(resp.status == expected, f"{method} {path}: HTTP {resp.status}: {text[:200]}")
        if raw or expected != 200:
            return text
        return json.loads(text)

    def until(self, path, ready, timeout=12):
        deadline = time.monotonic() + timeout
        last = None
        while time.monotonic() < deadline:
            check(self.process.poll() is None, f"Exited early: {self.process.returncode}")
            try:
                last = self.request(path)
                if ready(last):
                    return last
            except (ConnectionError, TimeoutError) as exc:
                last = exc
            time.sleep(0.06)
        raise AssertionError(f"Timeout waiting for {path}: {str(last)[:500]}")

    def rpc(self, method, params, *, blocked=False):
        result = self.request("/mcp", {"jsonrpc": "2.0", "id": 1,
                                       "method": method, "params": params})
        check(result["id"] == 1 and result["jsonrpc"] == "2.0", "Invalid MCP envelope")
        failed = "error" in result or bool(result["result"].get("isError"))
        check(failed == blocked, f"{method} {params} unexpected MCP reply: {str(result)[:300]}")
        return result.get("result")

    def tool(self, name, **kwargs):
        result = self.rpc("tools/call", {"name": name, "arguments": kwargs})
        text = result["content"][0]["text"]
        return text if name == "get_hotlap_csv" else json.loads(text)


def check_split_post(client):
    """The Windows accept loop must wait for separately delivered headers and JSON."""
    body = b'{"jsonrpc":"2.0","id":7,"method":"tools/list"}'
    with socket.create_connection((HOST, client.port), timeout=5) as sock:
        sock.sendall((f"POST /mcp HTTP/1.1\r\nHost: {HOST}:{client.port}\r\n"
                      f"Content-Type: application/json\r\nContent-Length: {len(body)}\r\n"
                      "Connection: close\r\n\r\n").encode())
        time.sleep(0.12)
        sock.sendall(body[:10])
        time.sleep(0.12)
        sock.sendall(body[10:])
        with http.client.HTTPResponse(sock) as response:
            response.begin()
            check(response.status == 200, "Split HTTP request failed")
            result = json.loads(response.read())
            check(result["id"] == 7 and {t["name"] for t in result["result"]["tools"]} == TOOLS,
                  "Split HTTP response was incomplete")
    print("Split HTTP headers and JSON body passed.")


def exercise(client, udp_port, mock, root):
    health = client.until(API + "health", lambda h: h.get("udp_port") == udp_port, 25)
    check(health["status"] == "ok" and health["standalone"]
          and health["engineer_mode"] == "mcp_only", "Bad health")
    html = client.request("/", raw=True)
    check("<html" in html and "radio/ask" in html, "Dashboard missing")
    settings = client.request(API + "settings")
    check(all(settings.get(k) == "" for k in KEYS), "Settings must redact all API keys")
    check(not settings["watch_command_file"] and not settings["auto_strategy_allow_mfd_actions"],
          "Standalone runtime did not constrain settings")
    client.request(API + "settings", {"engineer_mode": "deepseek_api"},
                   origin="https://foreign.invalid", expected=403)
    check(client.request(API + "settings")["engineer_mode"] == "mcp_only",
          "Cross-origin write changed settings")
    client.request(API + "settings", {"watch_command_file": True}, expected=400)
    client.request(API + "radio/outbound", expected=403)
    for path, payload in [("commands", {"pit_strategy_patch": {"box_this_lap": True}}),
                          ("radio/reply", {"radio_reply": "Box", "run_game_command": "Box"}),
                          ("radio/heartbeat", {"dll_version": "mock", "mfd_available": True})]:
        client.request(API + path, payload, expected=403)
    check_split_post(client)
    client.rpc("initialize", {"protocolVersion": "2025-03-26"})
    tools = client.rpc("tools/list", {})["tools"]
    check({t["name"] for t in tools} == TOOLS, "Unexpected MCP tools")
    client.rpc("tools/call", {"name": "execute_mfd_command",
                              "arguments": {"brake_bias_pct": 58}}, blocked=True)
    client.rpc("tools/call", {"name": "race_memory",
                              "arguments": {"action": "note", "note_text": "blocked"}},
               blocked=True)
    lines = [dict(jsonrpc="2.0", id=1, method="tools/list"),
             dict(jsonrpc="2.0", id=2, method="tools/call", params={"name":"execute_mfd_command"})]
    result = subprocess.run([str(EXE), "--mcp", "--data-dir", str(root)],
                            input="".join(json.dumps(line) + "\n" for line in lines),
                            encoding="utf-8", capture_output=True, check=True, timeout=10)
    allowed, rejected = map(json.loads, result.stdout.splitlines())
    check({t["name"] for t in allowed["result"]["tools"]} == TOOLS and "error" in rejected,
          "Stdio did not enforce the same restrictions as HTTP")
    print("Dashboard, settings redaction, origin checks and MCP restrictions passed.")

    for fmt in (2025, 2026):
        replay(fmt, udp_port)
        s = client.until(API + "summary",
                         lambda x: x["udp_format"] == fmt and x.get("final_classification"))
        check(s["session"]["network_game"] and s["final_classification"]["position"] == 1,
              "Official classification missing")
        rival = s["race_position"]["cars_ahead"][0]
        check(rival["telemetry_public"] is False and not rival.get("driver_name"),
              "Restricted rival not handled")
        summary = client.tool("get_telemetry_summary")
        check(summary["session"]["session_uid"] == str(fmt * 100), "Stale session")
        check(summary["car_setup"]["front_wing"] == 19, "Setup packet missing")
        laps = client.tool("list_recorded_laps")
        check(laps["total_completed_laps"] == 1, "Wrong number of recorded laps")
        trace = csv.DictReader(client.tool("get_hotlap_csv").splitlines())
        check(any(row["speed_kph"] == "247" for row in trace), "Speed missing from CSV")
        print(f"UDP {fmt}: online telemetry, final result, lap and trace passed.")

    latest = Path(health["export_dir"]) / "latest"
    saved = json.loads((latest / "summary.json").read_text(encoding="utf-8"))
    check(saved["udp_format"] == 2026 and saved["final_classification"]["position"] == 1,
          "Missing final result on disk")
    check((latest / "hotlap.csv").is_file(), "Missing hotlap export")
    memory = client.tool("race_memory", action="index")
    check(memory["weekends"], "No archived weekend")
    entry = next(iter(memory["weekends"]))
    content = client.tool("race_memory", action="read", entry_id=entry)["content"]
    check("P2→P1/2" in content, "Final classification missing from weekend memory")
    client.tool("race_memory", action="search", query="Race")
    question = client.request(API + "radio/ask", {"text": "More front wing?"})
    inbox = client.tool("get_radio_requests", only_pending=True)
    check(any(r["id"] == question["id"] for r in inbox["requests"]), "Radio request lost")
    reply = client.tool("reply_to_radio", request_id=question["id"],
                        radio_reply="Try 21 in the garage.", car_setup_patch={"front_wing": 21})
    check(not reply.get("queued_for_in_game_radio"), "Game bridge active")
    check(client.request(API + "health")["suggested_setup"]["front_wing"] == 21,
          "Setup suggestion missing")
    check(client.request(API + "summary")["car_setup"]["front_wing"] == 19,
          "Manual advice changed the reported setup")

    client.request(API + "settings", {"engineer_mode": "deepseek_api"}, origin=client.origin)
    question = client.request(API + "radio/ask", {"text": "Pace check?"}, origin=client.origin)

    def answer(data):
        return next((r for r in data["requests"] if r["id"] == question["id"]), {})

    record = answer(client.until(API + "radio/requests",
                                 lambda data: answer(data).get("status") in ("replied", "error")))
    check(record["radio_reply"] == "Hold pace.", f"Mock API failed: {record}")
    check(not record.get("linked_command_id"), "Model command accepted")
    path, auth, body = mock.calls[-1]
    check(path == "/v1/chat/completions" and auth == "Bearer " + KEYS["llm_api_key"],
          "Wrong model URL or API key lost during settings update")
    check(b"Pace check?" in body and b"HiddenTag" not in body, "Bad model context")
    check(not list(root.rglob("command_queue.json")), "Unexpected native command queue")
    changed = client.request(API + "settings", {"llm_base_url": client.origin + "/v1"},
                             origin=client.origin)
    check(changed["llm_api_key"] == "" and not client.request(API + "health")["llm_key_set"],
          "Existing model key survived endpoint change")
    print("Race memory, MCP radio, manual setup and mock model checks passed.")


def main():
    with tempfile.TemporaryDirectory(prefix="f1-test-") as folder, \
            http.server.ThreadingHTTPServer((HOST, 0), MockModel) as mock:
        mock.calls = []
        root = Path(folder)
        udp, port = free_port(socket.SOCK_DGRAM), free_port(socket.SOCK_STREAM)
        config = dict(KEYS, udp_port=udp, mcp_http_port=port, engineer_mode="mcp_only",
                      engineer_language="en", tts_provider="text_only",
                      auto_strategy_enabled=False, race_memory_enabled=True,
                      watch_command_file=True, auto_strategy_allow_mfd_actions=True,
                      race_memory_auto_capture=True, race_memory_auto_profile_reflection=False,
                      llm_base_url=f"http://{HOST}:{mock.server_port}/v1")
        (root / "config.json").write_text(json.dumps(config), encoding="utf-8")
        # A leftover addon command file must be ignored even with legacy options enabled.
        commands = root / "exports" / "commands"
        commands.mkdir(parents=True)
        (commands / "pending_setup.json").write_text(
            json.dumps({"pit_strategy_patch": {"box_this_lap": True}}), encoding="utf-8")
        thread = threading.Thread(target=mock.serve_forever, daemon=True)
        thread.start()
        try:
            with subprocess.Popen([str(EXE), "--no-browser", "--data-dir", folder],
                                  stdin=subprocess.PIPE) as process:
                try:
                    exercise(Client(process, port), udp, mock, root)
                finally:
                    try:
                        process.communicate(b"quit\n", timeout=12)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()
                        raise
                check(process.returncode == 0, f"Shutdown failed: {process.returncode}")
        finally:
            mock.shutdown()
            thread.join()
    print("Standalone smoke test passed.")


if __name__ == "__main__":
    main()
