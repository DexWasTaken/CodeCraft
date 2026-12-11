//! Updates: the newest release on GitHub, its installer, and starting that installer. Nothing about the
//! user or their projects is sent: there is one request for the release, and one for the download.

use std::cmp::Ordering;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::download::{hash, system};
use crate::setup::quiet;

/// The newest published release. GitHub leaves out drafts and pre-releases.
const LATEST: &str = "https://api.github.com/repos/DexWasTaken/CodeCraft/releases/latest";
/// The releases, and where their files download from.
pub const RELEASES: &str = "https://github.com/DexWasTaken/CodeCraft/releases/";
/// Where github.com sends a download on to. No other host is followed.
const FILE_HOSTS: [&str; 2] = ["release-assets.githubusercontent.com", "objects.githubusercontent.com"];
/// A developer stand-in for GitHub: a file with a release as the API gives it.
pub const FEED: &str = "CODECRAFT_UPDATE_FEED";
/// How often to ask GitHub, at most, unless asked by hand.
pub const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// What the installer may weigh.
const SIZES: std::ops::RangeInclusive<u64> = 1_000_000..=200_000_000;
/// Longer release notes are cut off.
const MAX_NOTES: usize = 20_000;
/// The file in the settings folder with when GitHub was asked, and what it said.
const SAVED: &str = "updates.json";
/// The folder in the settings folder for downloaded installers.
pub const FOLDER: &str = "updates";

/// A version as `1.2.3` or `1.2.3-beta.1`, compared the way semver does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    numbers: [u64; 3],
    pre: Vec<String>,
}

impl Version {
    /// `v` in front and build data after `+` are allowed.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.strip_prefix('v').unwrap_or(text);
        let text = text.split_once('+').map_or(text, |(version, _)| version);
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let mut numbers = [0; 3];
        let mut parts = core.split('.');
        for n in &mut numbers {
            *n = number(parts.next()?)?;
        }
        if parts.next().is_some() {
            return None;
        }
        let pre: Vec<String> = pre.map(|p| p.split('.').map(str::to_owned).collect()).unwrap_or_default();
        let fits = |id: &String| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        pre.iter().all(fits).then_some(Version { numbers, pre })
    }

    /// The version of this CodeCraft.
    pub fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version {
            numbers: [0; 3],
            pre: Vec::new(),
        })
    }
}

fn number(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if !digits || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    text.parse().ok()
}

impl Ord for Version {
    fn cmp(&self, other: &Version) -> Ordering {
        self.numbers
            .cmp(&other.numbers)
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                // A pre-release comes before the release itself.
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => compare_pre(&self.pre, &other.pre),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Version) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Numbers by value and before words, words by their letters, and fewer parts first.
fn compare_pre(a: &[String], b: &[String]) -> Ordering {
    for (x, y) in a.iter().zip(b) {
        let order = match (number(x), number(y)) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => x.cmp(y),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.numbers;
        write!(f, "{major}.{minor}.{patch}")?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre.join("."))?;
        }
        Ok(())
    }
}

/// A published release and its installer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// What is new, in Markdown.
    pub notes: String,
    /// The release on GitHub.
    pub page: String,
    pub installer: Installer,
}

/// The setup file of a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installer {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// In lower case, as GitHub worked it out when the file was uploaded.
    pub sha256: String,
}

/// The release in GitHub's answer, if it is one this updater can use.
pub fn read(answer: &Value) -> Result<Release, String> {
    if answer["draft"].as_bool() != Some(false) || answer["prerelease"].as_bool() != Some(false) {
        return Err("GitHub's answer isn't a published release".to_owned());
    }
    let tag = answer["tag_name"].as_str().unwrap_or_default();
    let version = Version::parse(tag)
        .filter(|v| v.pre.is_empty() && tag == format!("v{v}"))
        .ok_or_else(|| format!("the release is called \"{}\", not vX.Y.Z", tag.chars().take(40).collect::<String>()))?;
    let name = format!("CodeCraft-{version}-setup.exe");
    let assets = answer["assets"].as_array().map(Vec::as_slice).unwrap_or_default();
    let asset = assets
        .iter()
        .find(|a| a["name"].as_str() == Some(&name))
        .ok_or_else(|| format!("the release has no {name}"))?;
    let url = format!("{RELEASES}download/{tag}/{name}");
    if asset["browser_download_url"].as_str() != Some(&url) {
        return Err("the installer isn't where it should be".to_owned());
    }
    let size = asset["size"].as_u64().filter(|s| SIZES.contains(s)).ok_or("the installer has an odd size")?;
    let sha256 = asset["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("GitHub gives no checksum for the installer")?
        .to_ascii_lowercase();
    let notes: String = answer["body"]
        .as_str()
        .unwrap_or_default()
        .replace("\r\n", "\n")
        .chars()
        .take(MAX_NOTES)
        .collect();
    Ok(Release {
        version,
        notes,
        page: format!("{RELEASES}tag/{tag}"),
        installer: Installer { name, url, size, sha256 },
    })
}

/// curl of Windows, which reads no `.curlrc` (so nothing else is added to what is sent) and only speaks `https`.
fn curl() -> Command {
    let mut command = quiet(&system("curl.exe"));
    command.args([
        "--disable",
        "--fail",
        "--silent",
        "--show-error",
        "--proto",
        "=https",
        "--user-agent",
        "CodeCraft",
    ]);
    command
}

/// Ask GitHub for the newest release, or read the developer stand-in.
pub fn latest() -> Result<Value, String> {
    if let Some(file) = std::env::var_os(FEED) {
        let text = std::fs::read_to_string(&file).map_err(|e| format!("couldn't read {}: {e}", PathBuf::from(file).display()))?;
        return serde_json::from_str(&text).map_err(|_| "the stand-in isn't JSON".to_owned());
    }
    ask(LATEST)
}

fn ask(url: &str) -> Result<Value, String> {
    let mut command = curl();
    command
        .args(["--max-time", "30", "--max-filesize", "2000000", "--location", "--proto-redir", "=https"])
        .args([
            "--header",
            "Accept: application/vnd.github+json",
            "--header",
            "X-GitHub-Api-Version: 2022-11-28",
        ])
        .arg(url);
    let out = command.output().map_err(|e| format!("couldn't start curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("couldn't reach GitHub: {}", last_line(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|_| "GitHub's answer wasn't readable".to_owned())
}

fn last_line(text: &[u8]) -> String {
    let text = String::from_utf8_lossy(text);
    let line = text.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("it stopped without saying why");
    line.trim_start_matches("curl: ").chars().take(200).collect()
}

/// Download the installer into `dir` and check it. Returns where it is.
pub fn download(installer: &Installer, dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let file = dir.join(&installer.name);
    if check(installer, &file).is_ok() {
        return Ok(file);
    }
    let part = partial(installer, dir);
    let to = redirect(&installer.url)?;
    let mut command = curl();
    command
        .args(["--max-time", "900", "--max-filesize", &installer.size.to_string()])
        .arg("--output")
        .arg(&part)
        .arg(&to);
    let fetched = crate::setup::run(command).map_err(|why| format!("couldn't download it: {why}"));
    if let Err(why) = fetched.and_then(|()| check(installer, &part)) {
        let _ = std::fs::remove_file(&part);
        return Err(why);
    }
    std::fs::rename(&part, &file).map_err(|e| e.to_string())?;
    Ok(file)
}

/// Where the installer is while it downloads.
pub fn partial(installer: &Installer, dir: &Path) -> PathBuf {
    dir.join(format!("{}.part", installer.name))
}

/// github.com answers a download with a redirect to where the file is. That is followed only to GitHub's own
/// hosts, which curl can't be told itself.
fn redirect(url: &str) -> Result<String, String> {
    let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let mut command = curl();
    command
        .args([
            "--max-time",
            "30",
            "--max-filesize",
            "100000",
            "--output",
            nowhere,
            "--write-out",
            "%{redirect_url}",
        ])
        .arg(url);
    let out = command.output().map_err(|e| format!("couldn't start curl: {e}"))?;
    if !out.status.success() {
        return Err(format!("couldn't reach GitHub: {}", last_line(&out.stderr)));
    }
    let to = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if allowed(&to) {
        Ok(to)
    } else {
        Err("GitHub sent the download somewhere unexpected, so it wasn't used".to_owned())
    }
}

/// An `https` address on one of GitHub's file hosts, with no name or port in front of the path.
fn allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    FILE_HOSTS.contains(&host)
}

/// The file is the installer when its size and checksum are those GitHub gave.
pub fn check(installer: &Installer, file: &Path) -> Result<(), String> {
    let size = std::fs::metadata(file).map_err(|e| e.to_string())?.len();
    if size != installer.size {
        return Err(format!("the download is {size} bytes, not the {} that were expected", installer.size));
    }
    if hash(file).map_err(|e| e.to_string())? != installer.sha256 {
        return Err("the download isn't the file GitHub has, so it wasn't used".to_owned());
    }
    Ok(())
}

/// Only a copy that the setup file put there updates itself: its uninstaller is next to it.
pub fn installed() -> bool {
    let exe = std::env::current_exe().ok();
    cfg!(windows) && exe.as_deref().and_then(Path::parent).is_some_and(|dir| dir.join("unins000.exe").is_file())
}

/// How many CodeCraft windows are open, this one included. The installer can't replace a program that runs.
pub fn windows_open() -> Result<usize, String> {
    let mut command = quiet(&system("tasklist.exe"));
    command.args(["/FI", "IMAGENAME eq codecraft.exe", "/FO", "CSV", "/NH"]);
    let out = command.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(last_line(&out.stderr));
    }
    Ok(count_windows(&String::from_utf8_lossy(&out.stdout)))
}

fn count_windows(listed: &str) -> usize {
    listed.lines().filter(|l| l.to_ascii_lowercase().starts_with("\"codecraft.exe\"")).count()
}

/// Start the installer, after checking it once more. It closes what is left of CodeCraft, replaces it, and with
/// `again` starts it again. Its log goes next to it.
pub fn install(installer: &Installer, file: &Path, again: bool) -> Result<(), String> {
    check(installer, file)?;
    installer_command(file, again).spawn().map(drop).map_err(|e| e.to_string())
}

fn installer_command(file: &Path, again: bool) -> Command {
    let mut command = quiet(file);
    command.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]);
    command.arg(format!("/LOG={}", file.with_extension("log").display()));
    if again {
        command.arg("/START=1");
    }
    if let Some(dir) = file.parent() {
        command.current_dir(dir);
    }
    command.stdout(Stdio::null()).stderr(Stdio::null());
    command
}

/// What is kept in `updates.json` in the settings folder.
#[derive(Debug, Default, PartialEq)]
pub struct Saved {
    /// When GitHub last answered, in seconds since 1970.
    pub checked: u64,
    /// The newest version that ran with these settings.
    pub ran: Option<Version>,
    /// GitHub's last answer.
    pub answer: Option<Value>,
}

impl Saved {
    pub fn load(dir: &Path) -> Saved {
        let text = std::fs::read_to_string(dir.join(SAVED)).unwrap_or_default();
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return Saved::default();
        };
        Saved {
            checked: value["checked"].as_u64().unwrap_or(0),
            ran: value["ran"].as_str().and_then(Version::parse),
            answer: Some(value["answer"].clone()).filter(Value::is_object),
        }
    }

    /// Through a second file, so a crash never leaves half of one.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let value = serde_json::json!({
            "checked": self.checked,
            "ran": self.ran.as_ref().map(Version::to_string),
            "answer": self.answer,
        });
        let path = dir.join(SAVED);
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, value.to_string())?;
        std::fs::rename(&temp, path)
    }

    /// GitHub was asked less than a day ago.
    pub fn fresh(&self, now: u64) -> bool {
        self.checked <= now && now - self.checked < DAY.as_secs()
    }
}

/// Seconds since 1970.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// How long ago, in words.
pub fn ago(seconds: u64) -> String {
    let (n, unit) = match seconds {
        0..60 => return "just now".to_owned(),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// A line of release notes without Markdown's marks: `**`, `` ` ``, and links as their text.
pub fn plain(line: &str) -> String {
    let line = line.replace("**", "").replace('`', "");
    let mut out = String::with_capacity(line.len());
    let mut rest = line.as_str();
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some((text, tail)) = after.split_once("](") else { break };
        let Some(close) = tail.find(')') else { break };
        out.push_str(&rest[..open]);
        out.push_str(text);
        rest = &tail[close + 1..];
    }
    out.push_str(rest);
    out
}

/// A release as GitHub's API gives it, for tests.
#[cfg(test)]
pub fn sample(tag: &str) -> Value {
    let version = tag.trim_start_matches('v');
    let name = format!("CodeCraft-{version}-setup.exe");
    serde_json::json!({
        "tag_name": tag,
        "draft": false,
        "prerelease": false,
        "html_url": format!("{RELEASES}tag/{tag}"),
        "body": "## New in this one\r\n\r\n- **Updates:** a button",
        "assets": [{
            "name": name,
            "size": 8_313_091,
            "browser_download_url": format!("{RELEASES}download/{tag}/{name}"),
            "digest": "sha256:67CF1F1E4455F3C9A01DF58EED1CE675ACB630622C1F61C3CB826E4854C3DDDC",
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_compare_as_numbers_and_a_pre_release_comes_first() {
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("0.99.99"));
        assert!(v("0.4.0") > v("0.4.0-rc.1"));
        assert!(v("0.4.0-rc.2") > v("0.4.0-rc.1"));
        assert!(v("0.4.0-rc.10") > v("0.4.0-rc.9"));
        assert!(v("0.4.0-beta") > v("0.4.0-alpha.5"));
        assert!(v("0.4.0-alpha.1") > v("0.4.0-alpha"));
        assert_eq!(v("v0.3.0"), v("0.3.0+build.7"));
        assert_eq!(v("0.4.0-rc.1").to_string(), "0.4.0-rc.1");
    }

    #[test]
    fn versions_that_are_not_semver_are_refused() {
        for text in ["", "0.3", "0.3.0.1", "01.2.3", "a.b.c", "0.3.0-", "0.3.0-rc..1", "0.3.0-ü", "-1.0.0"] {
            assert_eq!(Version::parse(text), None, "{text}");
        }
    }

    #[test]
    fn this_version_is_the_one_in_cargo_toml() {
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn a_published_release_with_an_installer_and_its_checksum_is_read() {
        let release = read(&sample("v0.4.0")).unwrap();
        assert_eq!(release.version, v("0.4.0"));
        assert!(release.version > Version::current());
        assert_eq!(release.page, format!("{RELEASES}tag/v0.4.0"));
        assert_eq!(release.notes, "## New in this one\n\n- **Updates:** a button");
        assert_eq!(release.installer.name, "CodeCraft-0.4.0-setup.exe");
        assert_eq!(release.installer.sha256, "67cf1f1e4455f3c9a01df58eed1ce675acb630622c1f61c3cb826e4854c3dddc");
    }

    #[test]
    fn the_same_version_is_not_newer() {
        let release = read(&sample(&format!("v{}", env!("CARGO_PKG_VERSION")))).unwrap();
        assert!(release.version <= Version::current());
    }

    #[test]
    fn a_release_the_updater_cant_trust_is_refused() {
        let mut draft = sample("v0.4.0");
        draft["draft"] = true.into();
        assert!(read(&draft).unwrap_err().contains("published"));
        assert!(read(&sample("0.4.0")).unwrap_err().contains("vX.Y.Z"));
        assert!(read(&sample("v0.4.0-rc.1")).unwrap_err().contains("vX.Y.Z"));
        let mut elsewhere = sample("v0.4.0");
        elsewhere["assets"][0]["browser_download_url"] = "https://example.com/CodeCraft-0.4.0-setup.exe".into();
        assert!(read(&elsewhere).unwrap_err().contains("where it should be"));
        let mut unchecked = sample("v0.4.0");
        unchecked["assets"][0]["digest"] = Value::Null;
        assert!(read(&unchecked).unwrap_err().contains("checksum"));
        let mut other = sample("v0.4.0");
        other["assets"][0]["name"] = "CodeCraft-0.5.0-setup.exe".into();
        assert!(read(&other).unwrap_err().contains("no CodeCraft-0.4.0-setup.exe"));
        assert!(read(&Value::Null).is_err());
    }

    #[test]
    fn a_download_is_only_followed_to_githubs_file_hosts() {
        assert!(allowed("https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sp=r"));
        assert!(allowed("https://objects.githubusercontent.com/x"));
        for url in [
            "",
            "http://release-assets.githubusercontent.com/x",
            "https://release-assets.githubusercontent.com.example.com/x",
            "https://user@release-assets.githubusercontent.com/x",
            "https://release-assets.githubusercontent.com:8443/x",
            "https://example.com/release-assets.githubusercontent.com",
        ] {
            assert!(!allowed(url), "{url}");
        }
    }

    #[test]
    fn an_installer_whose_checksum_doesnt_match_is_refused() {
        let dir = std::env::temp_dir().join(format!("codecraft-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("CodeCraft-0.4.0-setup.exe");
        std::fs::write(&file, "abc").unwrap();
        let right = Installer {
            name: "CodeCraft-0.4.0-setup.exe".to_owned(),
            url: String::new(),
            size: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_owned(),
        };
        assert_eq!(check(&right, &file), Ok(()));
        let other = Installer {
            sha256: "0".repeat(64),
            ..right.clone()
        };
        assert!(check(&other, &file).unwrap_err().contains("isn't the file"));
        assert!(install(&other, &file, true).is_err());
        let longer = Installer { size: 4, ..right.clone() };
        assert!(check(&longer, &file).unwrap_err().contains("3 bytes"));
        // Already there and right, so nothing is downloaded.
        assert_eq!(download(&right, &dir), Ok(file));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(windows)]
    #[test]
    fn without_a_network_the_check_says_so() {
        // Nothing listens on port 1.
        let error = ask("https://127.0.0.1:1/").unwrap_err();
        assert!(error.starts_with("couldn't reach GitHub"), "{error}");
        assert!(redirect("https://127.0.0.1:1/").is_err());
    }

    #[test]
    fn the_installer_runs_silently_and_starts_codecraft_again_only_when_asked() {
        let file = Path::new(r"C:\settings\updates\CodeCraft-0.4.0-setup.exe");
        let args = |again| {
            installer_command(file, again)
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let log = format!("/LOG={}", file.with_extension("log").display());
        assert_eq!(args(false), ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", log.as_str()]);
        assert_eq!(args(true).last().map(String::as_str), Some("/START=1"));
    }

    #[test]
    fn other_windows_are_counted_from_tasklist() {
        let listed = "\"codecraft.exe\",\"1200\",\"Console\",\"1\",\"180,000 K\"\r\n\"CodeCraft.exe\",\"1300\",\"Console\",\"1\",\"90,000 K\"\r\n";
        assert_eq!(count_windows(listed), 2);
        assert_eq!(count_windows("INFO: No tasks are running which match the specified criteria.\r\n"), 0);
    }

    #[test]
    fn what_was_saved_comes_back_and_a_check_is_good_for_a_day() {
        let dir = std::env::temp_dir().join(format!("codecraft-update-saved-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Saved::load(&dir), Saved::default());
        let saved = Saved {
            checked: 1_000_000,
            ran: Some(v("0.3.0")),
            answer: Some(sample("v0.4.0")),
        };
        saved.save(&dir).unwrap();
        assert_eq!(Saved::load(&dir), saved);
        assert!(saved.fresh(1_000_000 + 3600));
        assert!(!saved.fresh(1_000_000 + DAY.as_secs()));
        // A clock that went back doesn't stop checks.
        assert!(!saved.fresh(10));
        std::fs::write(dir.join(SAVED), "not json").unwrap();
        assert_eq!(Saved::load(&dir), Saved::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn times_and_notes_read_as_plain_words() {
        assert_eq!(ago(5), "just now");
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(7200), "2 hours ago");
        assert_eq!(ago(3 * 86_400), "3 days ago");
        assert_eq!(
            plain("- **Tests:** run `pytest` from [the docs](https://x.y/z)."),
            "- Tests: run pytest from the docs."
        );
        assert_eq!(plain("a [b] c (d)"), "a [b] c (d)");
    }

    #[test]
    fn a_copy_built_by_cargo_is_not_installed() {
        assert!(!installed());
    }
}
