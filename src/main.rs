//! `set-o-meter`: the window comes in step 3.1 of the Rust plan; until then only `--preview [port]` runs. (app.py: main)

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--preview") => {
            let port = args.get(1).and_then(|p| p.parse().ok()).unwrap_or(8765);
            if let Err(e) = set_o_meter::preview::serve(port) {
                eprintln!("preview: {e}");
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("usage: set-o-meter --preview [port]");
            std::process::exit(2);
        }
    }
}
