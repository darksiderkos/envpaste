use std::process::ExitCode;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let settings = envpaste_cli::config::load();
    match envpaste_cli::commands::run(&argv, &settings) {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => {
            eprintln!("envpaste: {}", f.message);
            ExitCode::from(f.code)
        }
    }
}
