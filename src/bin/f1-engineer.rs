//! Dedicated standalone entry point. This binary never starts an addon host or DLL.
fn main() -> std::process::ExitCode {
    f1_ai_engineer::standalone::run(std::env::args().skip(1))
}
