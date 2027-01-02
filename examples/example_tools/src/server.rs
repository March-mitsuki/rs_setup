//! Just enough of a web server to try the online installer on one computer.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;

/// Serves the files that are directly in `dir`, until the program ends.
pub fn serve(listener: TcpListener, dir: PathBuf) {
    for stream in listener.incoming().flatten() {
        let dir = dir.clone();
        // Errors only mean that the client is gone.
        thread::spawn(move || answer(&stream, &dir));
    }
}

fn answer(stream: &TcpStream, dir: &Path) -> io::Result<()> {
    let mut reader = BufReader::new(stream);
    loop {
        let (mut name, mut range) = (String::new(), None);
        loop {
            let mut line = String::new();
            if reader.by_ref().take(8192).read_line(&mut line)? == 0 {
                return Ok(());
            }
            let line = line.trim();
            if line.is_empty() {
                break;
            }
            if let Some(rest) = line.strip_prefix("GET /") {
                name = rest.split(' ').next().unwrap_or_default().into();
            }
            let line = line.to_ascii_lowercase();
            if let Some(bytes) = line.strip_prefix("range: bytes=") {
                let bytes = bytes.split_once('-');
                range = bytes.and_then(|(a, b)| Some((a.parse().ok()?, b.parse::<u64>().ok()?)));
            }
        }
        send(stream, dir, &name, range)?;
    }
}

/// `range` is the first and the last byte.
fn send(
    mut stream: &TcpStream,
    dir: &Path,
    name: &str,
    range: Option<(u64, u64)>,
) -> io::Result<()> {
    let simple = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    let file = name.chars().all(simple).then(|| File::open(dir.join(name)));
    let file = file.and_then(|file| file.ok());
    let Some(mut file) = file.filter(|file| file.metadata().is_ok_and(|m| m.is_file())) else {
        return stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
    };
    let size = file.metadata()?.len();
    let (status, start, end) = match range {
        Some((start, last)) if start <= last && start < size => (
            "206 Partial Content",
            start,
            size.min(last.saturating_add(1)),
        ),
        Some(_) => {
            let head = "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\n\r\n";
            return stream.write_all(head.as_bytes());
        }
        None => ("200 OK", 0, size),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\n",
        end - start
    )?;
    if range.is_some() {
        write!(
            stream,
            "Content-Range: bytes {start}-{}/{size}\r\n",
            end - 1
        )?;
    }
    stream.write_all(b"\r\n")?;
    file.seek(SeekFrom::Start(start))?;
    io::copy(&mut file.take(end - start), &mut stream).map(drop)
}
