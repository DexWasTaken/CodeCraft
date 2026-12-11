//! Programs that CodeCraft downloads, such as shellcheck: one file from a fixed address, checked against a fixed checksum.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sha2::{Digest, Sha256};

use crate::setup::{DONE, quiet, run};

/// A program that is downloaded as it is, or as a zip file.
#[derive(Debug)]
pub struct Program {
    /// In the servers folder, with the version in its name.
    pub folder: &'static str,
    /// An `https` address of the release.
    pub url: &'static str,
    /// What the file must hash to, in lower case.
    pub sha256: &'static str,
    /// What the file must weigh.
    pub size: u64,
    /// The program in the folder: the file itself, or its place in the zip.
    pub exe: &'static str,
    pub zipped: bool,
}

pub const SHFMT: Program = Program {
    folder: "shfmt-v3.15.0",
    url: "https://github.com/mvdan/sh/releases/download/v3.15.0/shfmt_v3.15.0_windows_amd64.exe",
    sha256: "78a8d36b2e43fb791f47e34a8185f0252da0111dba89f86bc66482d0815859a5",
    size: 3_917_824,
    exe: "shfmt.exe",
    zipped: false,
};

pub const SHELLCHECK: Program = Program {
    folder: "shellcheck-v0.12.0",
    url: "https://github.com/koalaman/shellcheck/releases/download/v0.12.0/shellcheck-v0.12.0.zip",
    sha256: "42c9b96f4fe8a066c2895af28eb6ddfc95cc90ec17d0b7ddb8ced40237418507",
    size: 2_061_605,
    exe: "shellcheck.exe",
    zipped: true,
};

pub const CLANGD: Program = Program {
    folder: "clangd-23.1.0",
    url: "https://github.com/clangd/clangd/releases/download/23.1.0/clangd-windows-23.1.0.zip",
    sha256: "23412a240756a162e7b98a282f36aa2a23a88db5ce16a0cbc4fef7253768c810",
    size: 29_690_805,
    exe: "clangd_23.1.0/bin/clangd.exe",
    zipped: true,
};

pub const CLANG_FORMAT: Program = Program {
    folder: "clang-format-23.1.5",
    url: "https://files.pythonhosted.org/packages/7b/67/b91fb3483ca5cdb468fa5e72d836736de5ec29154cc3f58718de6192bc12/clang_format-23.1.5-py2.py3-none-win_amd64.whl",
    sha256: "18a4a1a698dd52ed4e288c97d99e93910f8f9d0128b266f65021ecf39c85d034",
    size: 1_537_547,
    exe: "clang_format/data/bin/clang-format.exe",
    zipped: true,
};

/// Go itself. It is one download for two rows: `gofmt` is in it, and so is the `go` that builds gopls.
pub const GO: Program = Program {
    folder: "go-1.27.5",
    url: "https://go.dev/dl/go1.27.5.windows-amd64.zip",
    sha256: "d32fac0b088b92c35df5c230fd5e8a71f3b68c5196c5c53dd349cbcb989e1847",
    size: 79_174_232,
    exe: "go/bin/go.exe",
    zipped: true,
};

pub const GOFMT: Program = Program { exe: "go/bin/gofmt.exe", ..GO };

/// Only one install at a time, so two rows that share a download don't fetch it twice.
static BUSY: Mutex<()> = Mutex::new(());

/// These are built for Windows, so that is where CodeCraft installs them.
pub const SUPPORTED: bool = cfg!(windows);

impl Program {
    /// The program, if it was installed into `dir`.
    pub fn installed(&self, dir: &Path) -> Option<PathBuf> {
        let folder = dir.join(self.folder);
        folder.join(DONE).is_file().then(|| folder.join(self.exe))
    }

    /// Download it into `dir`, check it and unpack it. Takes a while.
    pub fn install(&self, dir: Option<&Path>) -> Result<(), String> {
        if !SUPPORTED {
            return Err("it can only be installed on Windows".to_owned());
        }
        let dir = dir.ok_or("there is no settings folder to put it in")?;
        let _turn = BUSY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.installed(dir).is_some() {
            return Ok(());
        }
        let folder = dir.join(self.folder);
        // What an earlier try left half done.
        std::fs::remove_dir_all(&folder).or_else(gone).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let file = folder.join("download");
        fetch(self, &file)?;
        check(self, &file)?;
        if self.zipped {
            unzip(&file, &folder)?;
            std::fs::remove_file(&file).map_err(|e| e.to_string())?;
        } else {
            std::fs::rename(&file, folder.join(self.exe)).map_err(|e| e.to_string())?;
        }
        if !folder.join(self.exe).is_file() {
            return Err(format!("{} wasn't in the download", self.exe));
        }
        std::fs::write(folder.join(DONE), "").map_err(|e| e.to_string())
    }
}

fn gone(error: std::io::Error) -> std::io::Result<()> {
    if error.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(error) }
}

/// A program of Windows itself, not one that is found on `PATH` or in the folder we are in.
pub fn system(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    root.join("System32").join(name)
}

/// Windows has had `curl` since 2018. Only `https`, also after a redirect, and never more than was expected.
fn fetch(program: &Program, file: &Path) -> Result<(), String> {
    let mut command = quiet(&system("curl.exe"));
    command
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
        ])
        .args(["--max-time", "900", "--max-filesize", &program.size.to_string()])
        .arg("--output")
        .arg(file)
        .arg(program.url);
    run(command).map_err(|why| format!("couldn't be downloaded: {why}"))
}

fn check(program: &Program, file: &Path) -> Result<(), String> {
    let size = std::fs::metadata(file).map_err(|e| e.to_string())?.len();
    if size != program.size {
        return Err(format!("the download is {size} bytes, not the {} that were expected", program.size));
    }
    if hash(file).map_err(|e| e.to_string())? != program.sha256 {
        return Err("the download isn't the file that CodeCraft expected, so it wasn't used".to_owned());
    }
    Ok(())
}

pub fn hash(file: &Path) -> std::io::Result<String> {
    let mut reader = std::fs::File::open(file)?;
    let mut sha = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            return Ok(format!("{:x}", sha.finalize()));
        }
        sha.update(&buffer[..n]);
    }
}

/// `tar` of Windows reads zip files too, and doesn't write outside the folder.
fn unzip(file: &Path, folder: &Path) -> Result<(), String> {
    let mut command = quiet(&system("tar.exe"));
    command.arg("-xf").arg(file).arg("-C").arg(folder);
    run(command).map_err(|why| format!("couldn't be unpacked: {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [&Program; 6] = [&SHFMT, &SHELLCHECK, &CLANGD, &CLANG_FORMAT, &GO, &GOFMT];

    #[test]
    fn each_program_is_pinned_to_one_version_of_one_file() {
        for program in ALL {
            let hosts = ["https://github.com/", "https://go.dev/dl/", "https://files.pythonhosted.org/"];
            assert!(hosts.iter().any(|h| program.url.starts_with(h)), "{}", program.folder);
            assert!(program.sha256.len() == 64 && program.sha256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
            let version = program.folder.rsplit_once('-').unwrap().1.trim_start_matches('v');
            assert!(program.url.contains(version), "the address has the version of {}", program.folder);
            assert!(program.size > 1_000_000 && program.size < 100_000_000);
            assert_eq!(program.zipped, program.url.ends_with(".zip") || program.url.ends_with(".whl"));
            assert!(program.exe.ends_with(".exe") && !program.exe.starts_with('/') && !program.exe.contains(".."));
        }
    }

    #[test]
    fn a_file_is_only_used_when_its_size_and_checksum_are_right() {
        let dir = std::env::temp_dir().join(format!("codecraft-download-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("download");
        std::fs::write(&file, "abc").unwrap();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(hash(&file).unwrap(), abc);
        let right = Program { size: 3, sha256: abc, ..SHFMT };
        assert_eq!(check(&right, &file), Ok(()));
        let long = Program { size: 4, ..right };
        assert!(check(&long, &file).unwrap_err().contains("3 bytes, not the 4"));
        let other = Program {
            size: 3,
            sha256: SHFMT.sha256,
            ..SHFMT
        };
        assert!(check(&other, &file).unwrap_err().contains("isn't the file"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_program_counts_as_installed_when_its_mark_is_there() {
        let dir = std::env::temp_dir().join(format!("codecraft-installed-{}", std::process::id()));
        let folder = dir.join(CLANGD.folder);
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(CLANGD.installed(&dir), None);
        std::fs::write(folder.join(DONE), "").unwrap();
        assert_eq!(CLANGD.installed(&dir), Some(folder.join("clangd_23.1.0/bin/clangd.exe")));
        let _ = std::fs::remove_dir_all(dir);
    }
}
