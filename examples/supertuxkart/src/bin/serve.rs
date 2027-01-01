//! Serves what `package_game` made for the server:
//!
//! ```sh
//! cargo run -p supertuxkart --bin serve
//! ```

use std::net::TcpListener;
use std::path::PathBuf;

use clap::Parser;
use supertuxkart::server::serve;

/// Serves the files of the online installer to this computer
#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "target/supertuxkart/server")]
    dir: PathBuf,
    #[arg(long, default_value_t = 8000)]
    port: u16,
}

fn main() -> std::io::Result<()> {
    let Args { dir, port } = Args::parse();
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    println!("{} is at http://127.0.0.1:{port}", dir.display());
    serve(listener, dir);
    Ok(())
}
