//! Reserve every destination before writing any bytes. The filesystem's exclusive
//! create checks both existing inputs (including aliases) and colliding outputs.
//! A separate exists/canonicalize check would race with other writers.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::Path;

#[derive(Default)]
pub struct OutputSet<'a> {
    created: Vec<&'a Path>,
}

impl<'a> OutputSet<'a> {
    pub fn reserve(&mut self, path: &'a Path) -> io::Result<File> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
        self.created.push(path);
        Ok(file)
    }

    /// Keep the files only once all writes and flushes have succeeded.
    pub fn commit(mut self) {
        self.created.clear();
    }
}

impl Drop for OutputSet<'_> {
    fn drop(&mut self) {
        for path in &self.created {
            if let Err(e) = fs::remove_file(path) {
                eprintln!("{}: {e}", path.display());
            }
        }
    }
}
