
mod args;
mod ipc;
#[cfg(target_os = "macos")]
mod mac;
mod out;
mod pixels;

#[cfg(target_os = "macos")]
mod front;

fn main() {
    let a = match args::parse(std::env::args().skip(1).collect()) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}\n\n{}", args::HELP);
            std::process::exit(2);
        }
    };
    #[cfg(target_os = "macos")]
    front::main(a);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = a;
        eprintln!("aui-probe only runs on macOS.");
        std::process::exit(2);
    }
}
