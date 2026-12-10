use clap::Parser;

fn main() {
    let cli = xxun::cli::Cli::parse();
    match xxun::run(cli) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("error: {e:#}");
            std::process::exit(2);
        }
    }
}
