//! `std::fs`, each call told at debug level under the `file_io` target with its path and how it
//! went: for an Android player's output log, which is all we get to see where a file went
//! missing. Only Android's log filter shows them (`client::log_filter`).

use std::fs;
use std::io;
use std::path::Path;

pub use std::fs::{File, ReadDir};

pub const TARGET: &str = "file_io";

fn told<T>(op: &str, path: &Path, result: io::Result<T>, ok: impl FnOnce(&T) -> String) -> io::Result<T> {
    match &result {
        Ok(value) => tracing::debug!(target: TARGET, "{op} {}{}", path.display(), ok(value)),
        Err(e) => tracing::debug!(target: TARGET, "{op} {}: {e}", path.display()),
    }
    result
}

fn bytes(n: usize) -> String {
    format!(" ({n} bytes)")
}

fn nothing<T>(_: &T) -> String {
    String::new()
}

pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    let path = path.as_ref();
    told("read", path, fs::read(path), |b| bytes(b.len()))
}

pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    let path = path.as_ref();
    told("read", path, fs::read_to_string(path), |s| bytes(s.len()))
}

pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    let (path, contents) = (path.as_ref(), contents.as_ref());
    told("write", path, fs::write(path, contents), |_| bytes(contents.len()))
}

pub fn open(path: impl AsRef<Path>) -> io::Result<File> {
    let path = path.as_ref();
    told("open", path, File::open(path), nothing)
}

pub fn metadata(path: impl AsRef<Path>) -> io::Result<fs::Metadata> {
    let path = path.as_ref();
    told("metadata", path, fs::metadata(path), |m| {
        format!(" ({}, {} bytes)", if m.is_file() { "file" } else { "not a file" }, m.len())
    })
}

pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    told("create_dir_all", path, fs::create_dir_all(path), nothing)
}

pub fn read_dir(path: impl AsRef<Path>) -> io::Result<ReadDir> {
    let path = path.as_ref();
    told("read_dir", path, fs::read_dir(path), nothing)
}

pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    let (from, to) = (from.as_ref(), to.as_ref());
    let op = format!("rename to {}, from", to.display());
    told(&op, from, fs::rename(from, to), nothing)
}

pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    told("remove_file", path, fs::remove_file(path), nothing)
}

pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    let path = path.as_ref();
    told("remove_dir_all", path, fs::remove_dir_all(path), nothing)
}
