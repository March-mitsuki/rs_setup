//! Serves what an example made for the server:
//!
//! ```sh
//! cargo run -p example_tools --bin serve -- target/supertuxkart/server
//! ```

use std::net::TcpListener;
use std::path::PathBuf;

use clap::Parser;
use example_tools::server::serve;

/// Serves the files of an online installer to this computer
#[derive(Parser)]
struct Args {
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
