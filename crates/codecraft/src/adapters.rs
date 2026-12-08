//! Finding and installing debug adapters. They go into CodeCraft's own folder, in a fixed version and with a
//! checksum, and start by their full path, so a project can't put its own in their place.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use codecraft_dap::{Session, Start};
use codecraft_terminal::Launch;
use serde_json::json;

use crate::setup::{self, on_path, quiet};

const DEBUGPY: &str = "debugpy-1.8.22";
const SOURCE: &str = "https://files.pythonhosted.org/packages";
/// Written once everything else is there.
const DONE: &str = "installed";
/// The second number of the oldest Python 3 it works with.
const OLDEST: u32 = 10;

/// Which Python it is, which Windows it is for, and whether it is the one without a global lock.
const ASK: &str = "import sys, sysconfig; print(*sys.version_info[:2], sysconfig.get_platform(), sysconfig.get_config_var('Py_GIL_DISABLED') or 0)";
/// Check a file and unpack it.
const UNPACK: &str = "import sys, hashlib, zipfile
file, sum, folder = sys.argv[1:]
if hashlib.sha256(open(file, 'rb').read()).hexdigest() != sum: sys.exit('the download is damaged')
zipfile.ZipFile(file).extractall(folder)";

/// A file on PyPI.
struct Wheel {
    /// What it is for, as in its name.
    tag: &'static str,
    place: &'static str,
    sum: &'static str,
}

const fn wheel(tag: &'static str, place: &'static str, sum: &'static str) -> Wheel {
    Wheel { tag, place, sum }
}

/// For Python 3.10 and up, on usual Windows computers. These are the fast ones.
const WHEELS: [Wheel; 6] = [
    wheel(
        "cp310-cp310-win_amd64",
        "82/7f/633160132b80b424c6816391f239682435c6b77cdd58288d04b3443b9f80",
        "1bd0c6df3c68c0a3f71db8baa3780a953abb65537ec4b3bc6b935ad5b3b3d45c",
    ),
    wheel(
        "cp311-cp311-win_amd64",
        "32/1a/c086b883a4561017bfdd83c1bc70bf2b05ab6540ff767dedf207cadab938",
        "1e76339d5510bc17e9181dba9577508afcb21aad5728f1a55ef74d7d97d255f3",
    ),
    wheel(
        "cp312-cp312-win_amd64",
        "4b/fe/e7d3b72874cdd327bda295d1995a01e426857ae9cbaaba74fd997bc3afbc",
        "371a4ba4a5975eb958393903f3254cf983da7b1c7c178b3f987ee427f42515e3",
    ),
    wheel(
        "cp313-cp313-win_amd64",
        "d0/f5/c2b3e8260388d7b76bc4e5a3a29648a0ca47dca6a2721d6549ff2d944eee",
        "f49b1d6cecf326b63c06d7f517e4a6642777f758c58cb799e7bc5a6dd74721c2",
    ),
    wheel(
        "cp314-cp314-win_amd64",
        "94/53/5b4d91f7fffb9393ac907133201d1da0c070d57e463ee8e2ec1db3cb63b6",
        "d593a330297332ec435f3965c448b6d500e03f33675cf2063178bc76377a788e",
    ),
    wheel(
        "cp315-cp315-win_amd64",
        "7b/14/4fe9f46a9c825c8cbc6dc4aebc2a885b0bceb37ce2a37699c170482e7a40",
        "b17a4896520f1c6da09ce76ec8215df0b85b0b6f3617526a4c65c2315340875a",
    ),
];
/// For every other Python, a bit slower.
const ANY: Wheel = wheel(
    "py2.py3-none-any",
    "56/3d/c7dc9f35bc9e22cdb53679f844bee40fd5cff871862f60595869a433400d",
    "a9e9d3550e15ca479c59333e90845029190531f0cacfedab3b815a57bd913947",
);

/// The file for the Python that gave this answer to `ASK`.
fn pick(answer: &str) -> Result<&'static Wheel, String> {
    let parts: Vec<&str> = answer.split(' ').collect();
    let [major, minor, system, free] = parts.as_slice() else {
        return Err("This Python didn't say which version it is.".to_owned());
    };
    let version = minor.parse().ok().filter(|m| *major == "3" && *m >= OLDEST);
    let Some(version): Option<u32> = version else {
        return Err(format!(
            "Debugging needs Python 3.{OLDEST} or newer, and this project uses Python {major}.{minor}."
        ));
    };
    let fast = WHEELS.get((version - OLDEST) as usize).filter(|_| *system == "win-amd64" && *free == "0");
    Ok(fast.unwrap_or(&ANY))
}

/// What a program gets that is debugged.
#[derive(Clone, Debug)]
pub struct Debug {
    /// Where adapters go.
    pub dir: Option<PathBuf>,
    /// The user said it may be installed.
    pub install: bool,
    /// Lines from 0.
    pub breakpoints: BTreeMap<PathBuf, Vec<usize>>,
}

/// Why debugging can't start.
pub enum Trouble {
    /// The adapter isn't installed.
    Missing,
    Other(String),
}

impl Debug {
    /// Start the debugger for a Python file. `launch` becomes what to start in the terminal.
    pub fn python(&self, launch: &mut Launch, wake: impl Fn() + Send + 'static) -> Result<Session, Trouble> {
        let python = launch.program.clone();
        let answer = setup::output(&python, &["-I", "-c", ASK]);
        let wheel = pick(&answer.unwrap_or_default()).map_err(Trouble::Other)?;
        let dir = self
            .dir
            .as_ref()
            .ok_or_else(|| Trouble::Other("There is no settings folder for the debugger.".to_owned()))?;
        let folder = dir.join(format!("{DEBUGPY}-{}", wheel.tag));
        if !folder.join(DONE).is_file() {
            if !self.install {
                return Err(Trouble::Missing);
            }
            install(wheel, &python, &folder).map_err(|e| Trouble::Other(format!("debugpy couldn't be installed: {e}")))?;
        }
        let mut args = launch.args.iter().map(|a| a.to_string_lossy());
        let config = json!({
            "type": "python",
            "request": "launch",
            "python": [python.to_string_lossy()],
            "program": args.next(),
            "args": args.collect::<Vec<_>>(),
            "cwd": launch.folder.to_string_lossy(),
            "console": "integratedTerminal",
            "justMyCode": true,
            // Those would wait for a debugger of their own.
            "subProcess": false,
        });
        let mut command = quiet(&python);
        // `-I` keeps out everything that isn't Python's own or the adapter's.
        command.arg("-I").arg(folder.join("debugpy").join("adapter")).current_dir(std::env::temp_dir());
        let (session, start) = Session::start(&mut command, config, self.breakpoints.clone(), wake).map_err(Trouble::Other)?;
        into_launch(start, launch);
        Ok(session)
    }
}

/// Start what the adapter wants, with everything else as it was.
fn into_launch(start: Start, launch: &mut Launch) {
    let mut args = start.args.into_iter();
    if let Some(program) = args.next() {
        launch.program = program.into();
        launch.args = args.map(Into::into).collect();
    }
    launch.set.extend(start.env.into_iter().filter_map(|(name, value)| Some((name, value?.into()))));
}

fn install(wheel: &Wheel, python: &Path, folder: &Path) -> Result<(), String> {
    let name = format!("{DEBUGPY}-{}.whl", wheel.tag);
    let why = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(folder).map_err(why)?;
    let file = folder.join(&name);
    let curl = on_path("curl").ok_or("curl wasn't found")?;
    let mut get = quiet(&curl);
    get.args(["-fsSL", "--proto", "=https", "--connect-timeout", "20", "--max-time", "600", "-o"]);
    get.arg(&file).arg(format!("{SOURCE}/{}/{name}", wheel.place)).current_dir(std::env::temp_dir());
    setup::run(get)?;
    let mut unpack = quiet(python);
    unpack
        .args(["-I", "-c", UNPACK])
        .arg(&file)
        .arg(wheel.sum)
        .arg(folder)
        .current_dir(std::env::temp_dir());
    let done = setup::run(unpack);
    let _ = std::fs::remove_file(&file);
    done?;
    std::fs::write(folder.join(DONE), "").map_err(why)
}

/// The folders of every installed debugger.
fn installed(dir: Option<&Path>) -> impl Iterator<Item = PathBuf> {
    let all = dir.map(setup::folders).unwrap_or_default().into_iter();
    all.filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("debugpy-")) && f.join(DONE).is_file())
}

pub fn is_installed(dir: Option<&Path>) -> bool {
    installed(dir).next().is_some()
}

pub fn remove(dir: Option<&Path>) -> std::io::Result<()> {
    for folder in installed(dir) {
        // First the mark, so half of it never counts as installed.
        std::fs::remove_file(folder.join(DONE))?;
        std::fs::remove_dir_all(folder)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_python_gets_the_right_file() {
        let tag = |answer: &str| pick(answer).map(|w| w.tag).map_err(|e| e.chars().take(26).collect::<String>());
        assert_eq!(tag("3 10 win-amd64 0"), Ok("cp310-cp310-win_amd64"));
        assert_eq!(tag("3 14 win-amd64 0"), Ok("cp314-cp314-win_amd64"));
        // Without the lock, for another processor, and newer than this list.
        for other in ["3 14 win-amd64 1", "3 13 win-arm64 0", "3 16 win-amd64 0"] {
            assert_eq!(tag(other), Ok(ANY.tag));
        }
        assert_eq!(tag("3 9 win-amd64 0"), Err("Debugging needs Python 3.1".to_owned()));
        assert!(tag("2 7 win-amd64 0").is_err() && tag("").is_err());
    }
}
