use asterune_platform::fs::File;
use asterune_platform::time::Duration;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};

pub const PORT: u16 = 8080;
const LONGEST_REQUEST: u64 = 64 << 10;

pub struct LocalSite {
    listener: TcpListener,
    root: PathBuf,
}

impl LocalSite {
    pub fn open(root: &Path, port: Option<u16>) -> Result<Self> {
        let root = root
            .canonicalize()
            .with_context(|| format!("failed to open {}", root.display()))?;
        if !asterune_platform::fs::is_file(root.join("index.html")) {
            bail!("{} has no index.html", root.display());
        }
        let open = |port: u16| TcpListener::bind((Ipv4Addr::LOCALHOST, port));
        let listener = match port {
            Some(port) => open(port).with_context(|| format!("Port {port} is already in use"))?,
            None => open(PORT).or_else(|_| open(0))?,
        };
        Ok(Self { listener, root })
    }

    pub fn url(&self) -> String {
        let port = self.listener.local_addr().map_or(0, |at| at.port());
        format!("http://localhost:{port}/")
    }

    pub fn run(self) {
        for stream in self.listener.incoming().flatten() {
            let root = self.root.clone();
            asterune_platform::thread::later(move || {
                let _ = answer(&stream, &root);
            });
        }
    }
}

fn answer(mut stream: &TcpStream, root: &Path) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut lines = BufReader::new(stream.take(LONGEST_REQUEST)).lines();
    let request = lines.next().transpose()?.unwrap_or_default();
    while lines
        .next()
        .transpose()?
        .is_some_and(|line| !line.is_empty())
    {}
    let mut words = request.split(' ');
    let (method, target) = (words.next(), words.next().unwrap_or_default());
    if !matches!(method, Some("GET" | "HEAD")) {
        return stream.write_all(b"HTTP/1.1 405 Method Not Allowed\r\nConnection: close\r\n\r\n");
    }
    let Some(path) = file_for(root, target) else {
        return stream.write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
    };
    let mut file = File::open(&path)?;
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\n\
         Cache-Control: no-cache\r\nConnection: close\r\n\r\n",
        content_type(&path),
        file.metadata()?.len()
    )?;
    if method == Some("GET") {
        io::copy(&mut file, &mut stream)?;
    }
    Ok(())
}

fn file_for(root: &Path, target: &str) -> Option<PathBuf> {
    let path = target.split(['?', '#']).next()?.strip_prefix('/')?;
    let path = PathBuf::from(unescaped(path)?);
    let inside = |part: Component| matches!(part, Component::Normal(_));
    if !path.components().all(inside) {
        return None;
    }
    let mut path = root.join(path);
    if asterune_platform::fs::is_dir(&path) {
        path.push("index.html");
    }
    let path = path.canonicalize().ok()?;
    (path.starts_with(root) && asterune_platform::fs::is_file(&path)).then_some(path)
}

fn unescaped(path: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(path.len());
    let mut parts = path.split('%');
    bytes.extend_from_slice(parts.next()?.as_bytes());
    for part in parts {
        bytes.push(u8::from_str_radix(part.get(..2)?, 16).ok()?);
        bytes.extend_from_slice(&part.as_bytes()[2..]);
    }
    String::from_utf8(bytes).ok()
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("gz") => "application/gzip",
        Some("png") => "image/png",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(tag: &str) -> PathBuf {
        let around = asterune_testkit::scratch(tag).canonicalize().unwrap();
        asterune_platform::fs::write(around.join("secret"), "secret").unwrap();
        let root = around.join("game");
        asterune_platform::fs::create_dir_all(root.join("player")).unwrap();
        asterune_platform::fs::write(root.join("index.html"), "page").unwrap();
        asterune_platform::fs::write(root.join("player/start it.js"), "script").unwrap();
        root
    }

    fn ask(root: &Path, request: &str) -> String {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut visitor = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        write!(visitor, "{request} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        answer(&listener.accept().unwrap().0, root).unwrap();
        let mut said = String::new();
        visitor.read_to_string(&mut said).unwrap();
        said
    }

    #[test]
    fn serves_files_with_type_and_length() {
        let root = site("serve-files");
        let page = ask(&root, "GET /?level=2");
        assert!(page.starts_with("HTTP/1.1 200 OK\r\n"), "{page}");
        assert!(page.contains("Content-Type: text/html"), "{page}");
        assert!(page.ends_with("\r\n\r\npage"), "{page}");
        let script = ask(&root, "HEAD /player/start%20it.js");
        assert!(script.contains("Content-Type: text/javascript"), "{script}");
        assert!(script.contains("Content-Length: 6\r\n"), "{script}");
        assert!(script.ends_with("\r\n\r\n"), "HEAD has no body: {script}");
    }

    #[test]
    fn rejects_paths_outside_folder() {
        let root = site("serve-outside");
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("../secret"), root.join("link")).unwrap();
        for target in [
            "/../secret",
            "/%2e%2e/secret",
            "/player/../../secret",
            "//etc/passwd",
            "/link",
        ] {
            let said = ask(&root, &format!("GET {target}"));
            assert!(said.starts_with("HTTP/1.1 404 "), "{target}: {said}");
        }
        assert!(ask(&root, "POST /").starts_with("HTTP/1.1 405 "));
    }
}
