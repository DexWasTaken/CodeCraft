//! Making a project from a template, and cloning one. Small templates are written here; for the larger
//! frameworks their own generator runs.

use std::path::{Path, PathBuf};

use crate::setup::{on_path, python, quiet, run};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    Empty,
    Website,
    Node,
    Express,
    Python,
    Rust,
    Vite,
    React,
    Vue,
    Svelte,
    Next,
}

/// What to make, and where.
#[derive(Clone, Debug)]
pub struct Plan {
    pub template: Template,
    pub folder: PathBuf,
    pub typescript: bool,
    pub git: bool,
    /// Also do what [`Template::extra`] says.
    pub extra: bool,
}

type Files = Vec<(&'static str, String)>;

impl Template {
    pub const OWN: [Template; 6] = [
        Template::Empty,
        Template::Website,
        Template::Node,
        Template::Express,
        Template::Python,
        Template::Rust,
    ];
    pub const GENERATED: [Template; 5] = [Template::React, Template::Vue, Template::Svelte, Template::Next, Template::Vite];

    pub fn name(self) -> &'static str {
        match self {
            Template::Empty => "Empty project",
            Template::Website => "Website",
            Template::Node => "Node.js",
            Template::Express => "Express",
            Template::Python => "Python",
            Template::Rust => "Rust",
            Template::Vite => "Vite",
            Template::React => "React",
            Template::Vue => "Vue",
            Template::Svelte => "Svelte",
            Template::Next => "Next.js",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Template::Empty => "A folder with nothing in it.",
            Template::Website => "A page with a stylesheet and a script. Open index.html in a browser to see it.",
            Template::Node => "A program that runs with Node.js.",
            Template::Express => "A small web server with one page and one JSON route.",
            Template::Python => "A program in main.py.",
            Template::Rust => "A program in src/main.rs, to run with cargo.",
            Template::Vite => "A web app without a framework, with Vite to run and build it.",
            Template::React => "A React app, with Vite to run and build it.",
            Template::Vue => "A Vue app, with Vite to run and build it.",
            Template::Svelte => "A Svelte app, with Vite to run and build it.",
            Template::Next => "A Next.js app with its recommended settings.",
        }
    }

    /// A file with the icon to show.
    pub fn icon(self, typescript: bool) -> &'static Path {
        Path::new(match self {
            Template::Empty => "",
            Template::Website => "a.html",
            Template::Python => "a.py",
            Template::Rust => "a.rs",
            _ if typescript => "a.ts",
            _ => "a.js",
        })
    }

    /// Whether it comes in JavaScript and TypeScript.
    pub fn has_types(self) -> bool {
        !matches!(self, Template::Empty | Template::Website | Template::Python | Template::Rust)
    }

    /// Something more that can be done, as a label.
    pub fn extra(self, typescript: bool) -> Option<&'static str> {
        match self {
            Template::Python => Some("Create a virtual environment (.venv)"),
            // Plain Node.js needs no packages.
            Template::Node if !typescript => None,
            t if t.has_types() => Some("Install its packages (npm install)"),
            _ => None,
        }
    }

    /// What npm is asked to run for this one.
    pub fn generator(self, typescript: bool) -> Option<Vec<&'static str>> {
        let vite = |js, ts| {
            let template = if typescript { ts } else { js };
            Some(vec!["create", "--yes", "vite@latest", ".", "--", "--template", template, "--no-interactive"])
        };
        match self {
            Template::Vite => vite("vanilla", "vanilla-ts"),
            Template::React => vite("react", "react-ts"),
            Template::Vue => vite("vue", "vue-ts"),
            Template::Svelte => vite("svelte", "svelte-ts"),
            Template::Next => {
                let language = if typescript { "--ts" } else { "--js" };
                let options = [language, "--yes", "--use-npm", "--skip-install", "--disable-git"];
                Some(["create", "--yes", "next-app@latest", ".", "--"].into_iter().chain(options).collect())
            }
            _ => None,
        }
    }

    /// The files of a template of our own, for a project called `name`.
    fn files(self, name: &str, typescript: bool) -> Files {
        let package = package_name(name);
        let own = |text: &str| text.replace("NAME", &package);
        match (self, typescript) {
            (Template::Website, _) => {
                let title = name.replace('&', "&amp;").replace('<', "&lt;");
                vec![
                    ("index.html", include_str!("../templates/website/index.html").replace("NAME", &title)),
                    ("style.css", include_str!("../templates/website/style.css").to_owned()),
                    ("script.js", include_str!("../templates/website/script.js").to_owned()),
                ]
            }
            (Template::Node, false) => vec![
                ("package.json", own(include_str!("../templates/node/package.json"))),
                ("src/index.js", "console.log('Hello, world!');\n".to_owned()),
                (".gitignore", "node_modules/\n.env\n".to_owned()),
            ],
            (Template::Node, true) => vec![
                ("package.json", own(include_str!("../templates/node-ts/package.json"))),
                ("tsconfig.json", include_str!("../templates/tsconfig.json").to_owned()),
                ("src/index.ts", "const name: string = 'world';\n\nconsole.log(`Hello, ${name}!`);\n".to_owned()),
                (".gitignore", "node_modules/\n.env\n".to_owned()),
            ],
            (Template::Express, false) => vec![
                ("package.json", own(include_str!("../templates/express/package.json"))),
                ("src/index.js", include_str!("../templates/express/index.js").to_owned()),
                (".gitignore", "node_modules/\n.env\n".to_owned()),
            ],
            (Template::Express, true) => vec![
                ("package.json", own(include_str!("../templates/express-ts/package.json"))),
                ("tsconfig.json", include_str!("../templates/tsconfig.json").to_owned()),
                // The same code is fine in both.
                ("src/index.ts", include_str!("../templates/express/index.js").to_owned()),
                (".gitignore", "node_modules/\n.env\n".to_owned()),
            ],
            (Template::Python, _) => vec![
                (
                    "main.py",
                    "def main() -> None:\n    print(\"Hello, world!\")\n\n\nif __name__ == \"__main__\":\n    main()\n".to_owned(),
                ),
                (".gitignore", ".venv/\n__pycache__/\n.env\n".to_owned()),
            ],
            (Template::Rust, _) => vec![
                (
                    "Cargo.toml",
                    format!(
                        "[package]\nname = \"{}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n",
                        crate_name(name)
                    ),
                ),
                ("src/main.rs", "fn main() {\n    println!(\"Hello, world!\");\n}\n".to_owned()),
                (".gitignore", "/target\n".to_owned()),
            ],
            _ => Vec::new(),
        }
    }
}

/// `name` as npm wants it: small letters, digits and dashes.
fn package_name(name: &str) -> String {
    let dashed: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let parts: Vec<&str> = dashed.split('-').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() { "project".to_owned() } else { parts.join("-") }
}

/// Like `package_name`, but a crate can't start with a digit or be called like these.
fn crate_name(name: &str) -> String {
    let name = package_name(name);
    let taken = [
        "test", "core", "std", "alloc", "fn", "self", "super", "crate", "mod", "use", "type", "match", "loop", "move",
    ];
    if name.starts_with(|c: char| c.is_ascii_digit()) || taken.contains(&name.as_str()) {
        format!("app-{name}")
    } else {
        name
    }
}

/// Why nothing can be put in `folder`.
pub fn blocked(folder: &Path) -> Option<&'static str> {
    if !folder.is_absolute() || folder.file_name().is_none() {
        return Some("Give a full path, such as C:\\Projects\\my-app.");
    }
    if folder.is_file() {
        return Some("There is a file with this name.");
    }
    let mut inside = std::fs::read_dir(folder).into_iter().flatten();
    inside.next().is_some().then_some("This folder already has files in it.")
}

/// Make a project. When it is there but something after that went wrong, says what.
pub fn make(plan: &Plan) -> Result<Option<String>, String> {
    let Plan { template, folder, .. } = plan;
    if let Some(why) = blocked(folder) {
        return Err(why.to_owned());
    }
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let made = match template.generator(plan.typescript) {
        Some(args) => npm(folder, &args),
        None => {
            let name = folder.file_name().unwrap_or_default().to_string_lossy();
            write(folder, &template.files(&name, plan.typescript)).map_err(|e| e.to_string())
        }
    };
    if let Err(why) = made {
        // Only when it is still empty.
        let _ = std::fs::remove_dir(folder);
        return Err(why);
    }
    let mut wrong = Vec::new();
    if plan.git
        && let Err(e) = git(folder, &["init"])
    {
        wrong.push(format!("The Git repository couldn't be made: {e}"));
    }
    if plan.extra && template.extra(plan.typescript).is_some() {
        if *template == Template::Python {
            if let Err(e) = environment(folder) {
                wrong.push(format!("The virtual environment couldn't be made: {e}"));
            }
        } else if let Err(e) = npm(folder, &["install", "--no-audit", "--no-fund"]) {
            wrong.push(format!("The packages couldn't be installed: {e}"));
        }
    }
    Ok((!wrong.is_empty()).then(|| wrong.join(" ")))
}

fn write(folder: &Path, files: &Files) -> std::io::Result<()> {
    for (name, text) in files {
        let path = folder.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, text.replace("\r\n", "\n"))?;
    }
    Ok(())
}

fn npm(folder: &Path, args: &[&str]) -> Result<(), String> {
    let npm = on_path("npm").ok_or("npm wasn't found. Install Node.js and restart CodeCraft.")?;
    let mut command = quiet(&npm);
    command.args(args).current_dir(folder);
    run(command)
}

fn git(folder: &Path, args: &[&str]) -> Result<(), String> {
    let git = on_path("git").ok_or("Git wasn't found. Install it and restart CodeCraft.")?;
    let mut command = quiet(&git);
    // There is no terminal to ask for a password in. Git's own window still can.
    command.args(args).current_dir(folder).env("GIT_TERMINAL_PROMPT", "0");
    run(command)
}

fn environment(folder: &Path) -> Result<(), String> {
    let python = python().ok_or("Python wasn't found")?;
    let mut command = quiet(&python);
    command.args(["-m", "venv", ".venv"]).current_dir(folder);
    run(command)
}

/// What Git would call the folder for `url`.
pub fn repo_name(url: &str) -> &str {
    let url = url.trim().trim_end_matches(['/', '\\']);
    let url = url.strip_suffix("/.git").or(url.strip_suffix("\\.git")).unwrap_or(url);
    let name = url.rsplit(['/', ':', '\\']).next().unwrap_or_default();
    name.strip_suffix(".git").unwrap_or(name)
}

pub fn clone(url: &str, folder: &Path) -> Result<Option<String>, String> {
    if let Some(why) = blocked(folder) {
        return Err(why.to_owned());
    }
    let parent = folder.parent().unwrap_or(folder);
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    // After `--` nothing is an option, whatever the address looks like.
    git(parent, &["clone", "--", url.trim(), &folder.to_string_lossy()])?;
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fit_npm_and_cargo() {
        assert_eq!(["My App", "é_x!", "--", "a.b"].map(package_name), ["my-app", "x", "project", "a-b"]);
        assert_eq!(["2048", "test", "ok"].map(crate_name), ["app-2048", "app-test", "ok"]);
        let urls = ["https://x.com/a/b.git", "git@x.com:a/b.git/", "C:\\r\\b\\.git", ""];
        assert_eq!(urls.map(repo_name), ["b", "b", "b", ""]);
    }

    #[test]
    fn templates_are_written_once() {
        let dir = std::env::temp_dir().join(format!("codecraft-create-{}", std::process::id()));
        for (n, template) in Template::OWN.into_iter().enumerate() {
            for typescript in [false, true] {
                let plan = Plan {
                    template,
                    folder: dir.join(format!("My App {n} {typescript}")),
                    typescript,
                    git: false,
                    extra: false,
                };
                assert_eq!(make(&plan), Ok(None));
                let package = std::fs::read_to_string(plan.folder.join("package.json"));
                assert_eq!(package.is_ok(), template.has_types());
                if let Ok(package) = package {
                    let json: serde_json::Value = serde_json::from_str(&package).unwrap();
                    assert_eq!(json["name"], format!("my-app-{n}-{typescript}"));
                }
                assert_eq!(make(&plan).is_ok(), template == Template::Empty, "never over other files");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
