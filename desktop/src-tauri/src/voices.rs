//! The file with the neural voices, which is downloaded only when asked for.

use frequency_core::audio::voice::Neural;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Made by scripts/build-voices.py.
const URL: &str =
    "https://github.com/void-vbs/frequency/releases/download/voices-1/frequency-voices-1.safetensors";
const SIZE: u64 = 19_876_848;
const SHA256: &str = "d60f229ce7440bd255197a36d7ea2ae8322ff24f4e214d610609110bda600808";

pub fn path(folder: &Path) -> PathBuf {
    folder.join("frequency-voices-1.safetensors")
}

pub fn present(folder: &Path) -> bool {
    path(folder).metadata().is_ok_and(|m| m.len() == SIZE)
}

pub fn load(folder: &Path) -> Option<Box<Neural>> {
    Neural::parse(&std::fs::read(path(folder)).ok()?).ok().map(Box::new)
}

pub fn remove(folder: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path(folder))
}

/// `progress` gets the percentage and answers whether to go on.
pub fn download(folder: &Path, progress: impl FnMut(u8) -> bool) -> Result<(), &'static str> {
    fetch(URL, &path(folder), SIZE, SHA256, progress)
}

fn fetch(
    url: &str,
    path: &Path,
    size: u64,
    sha256: &str,
    mut progress: impl FnMut(u8) -> bool,
) -> Result<(), &'static str> {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(1800)))
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(|_| "download_failed")?;
    let mut body = response.body_mut().as_reader();
    let temporary = path.with_extension("part");
    let result = (|| {
        let mut file = File::create(&temporary).map_err(|_| "save_failed")?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 1 << 16];
        let mut done = 0;
        loop {
            let read = body.read(&mut buffer).map_err(|_| "download_failed")?;
            if read == 0 {
                break;
            }
            done += read as u64;
            if done > size {
                return Err("download_damaged");
            }
            hash.update(&buffer[..read]);
            file.write_all(&buffer[..read]).map_err(|_| "save_failed")?;
            if !progress((done * 100 / size) as u8) {
                return Err("download_cancelled");
            }
        }
        let found: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if found != sha256 {
            return Err("download_damaged");
        }
        file.sync_all().map_err(|_| "save_failed")?;
        drop(file);
        std::fs::rename(&temporary, path).map_err(|_| "save_failed")
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Answers a single request with these bytes.
    fn server(answer: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/voices", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let _ = stream.write_all(&answer);
        });
        url
    }

    fn ok(body: &[u8], length: usize) -> Vec<u8> {
        let mut answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n").into_bytes();
        answer.extend(body);
        answer
    }

    #[test]
    #[ignore = "needs the internet"]
    fn github_can_be_reached() {
        // The installer, which is not what was asked for, through a redirection.
        let url =
            "https://github.com/void-vbs/frequency/releases/download/v0.1.0/Frequency-Setup-0.1.0-x64.exe";
        let path = std::env::temp_dir().join(format!("frequency-https-test-{}", std::process::id()));
        assert_eq!(fetch(url, &path, 1, "", |_| true), Err("download_damaged"));
    }

    #[test]
    #[ignore = "needs the file of voices"]
    fn the_file_to_publish_is_accepted() {
        let file = std::fs::read(std::env::var("FREQUENCY_VOICES").unwrap()).unwrap();
        let folder = std::env::temp_dir().join(format!("frequency-voices-file-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(!present(&folder));
        let url = server(ok(&file, file.len()));
        assert_eq!(fetch(&url, &path(&folder), SIZE, SHA256, |_| true), Ok(()));
        assert!(present(&folder));
        assert!(load(&folder).is_some());
        remove(&folder).unwrap();
        std::fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn only_the_right_file_is_kept() {
        const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let folder = std::env::temp_dir().join(format!("frequency-voices-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("voices.bin");
        let get = |answer: Vec<u8>, go_on: bool| {
            let mut last = 0;
            let result = fetch(&server(answer), &path, 3, ABC, |p| {
                last = p;
                go_on
            });
            assert!(!path.with_extension("part").exists());
            (result, last, path.exists())
        };
        assert_eq!(get(ok(b"abd", 3), true), (Err("download_damaged"), 100, false));
        assert_eq!(get(ok(b"abcd", 4), true).0, Err("download_damaged"));
        assert_eq!(get(ok(b"ab", 3), true).0, Err("download_failed"), "cut half way");
        assert_eq!(
            get(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".into(), true).0,
            Err("download_failed")
        );
        assert_eq!(get(ok(b"abc", 3), false).0, Err("download_cancelled"));
        assert_eq!(get(ok(b"abc", 3), true), (Ok(()), 100, true));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
