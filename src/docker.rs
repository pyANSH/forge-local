//! A thin layer over the docker command, on this computer or, from Windows, inside a WSL distribution. Values are
//! handed over through its environment, never on a command line, where any user of the computer could read them.

use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

#[derive(Default)]
pub struct Call<'a> {
    pub env: Option<&'a BTreeMap<String, String>>,
    pub stdin: Option<&'a [u8]>,
}

/// Every program Forge starts goes through here: on Windows it would otherwise open a console window each time.
pub fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    command
}

/// Where a project's containers run.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Docker {
    Here,
    /// The Docker of this WSL distribution, used from Windows.
    Wsl(String),
}

/// Runs what arrives on the first line of standard input; the rest stays for the program itself.
const WSL_RUNNER: &str = r#"read -r s;eval "$(echo $s|base64 -d)""#;
const SKIP: [&str; 6] = ["node_modules", ".git", ".venv", ".forge-venv", ".next", "target"];

impl Docker {
    /// `wsl:Ubuntu`, or anything else for this computer itself.
    pub fn named(place: &str) -> Self {
        place.strip_prefix("wsl:").map_or(Self::Here, |d| Self::Wsl(d.into()))
    }
    pub fn name(&self) -> String {
        match self {
            Self::Here => "here".into(),
            Self::Wsl(d) => format!("wsl:{d}"),
        }
    }

    pub fn output<S: AsRef<str>>(&self, program: &str, args: &[S], options: &Call) -> Result<Output> {
        let mut child = self.start(program, args, options)?;
        let out = child.wait_with_output_of(program)?;
        Ok(out)
    }

    /// Starts a program with its output captured.
    pub fn start<S: AsRef<str>>(&self, program: &str, args: &[S], options: &Call) -> Result<Running> {
        let mut input = Vec::new();
        let mut command = match self {
            Self::Here => {
                let mut c = command(program);
                c.args(args.iter().map(AsRef::as_ref));
                c.envs(options.env.into_iter().flatten());
                c
            }
            Self::Wsl(distribution) => {
                let mut script = format!("PATH=\"$PATH:$HOME/.local/bin\"\n{} {program}", with_env(options.env.into_iter().flatten()));
                for arg in args {
                    script += &format!(" {}", quoted(arg.as_ref()));
                }
                input = format!("{}\n", base64(script.as_bytes())).into_bytes();
                let mut c = command("wsl.exe");
                c.args(["-d", distribution, "--exec", "sh", "-c", WSL_RUNNER]).env("WSL_UTF8", "1");
                // It would complain when Forge was started from a folder that this distribution can't see.
                c.current_dir(std::env::temp_dir());
                c
            }
        };
        input.extend(options.stdin.unwrap_or_default());
        command.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(if input.is_empty() { Stdio::null() } else { Stdio::piped() });
        let mut child = command.spawn().with_context(|| match (self, program) {
            (Self::Wsl(_), _) => "WSL isn't installed".to_string(),
            (_, "docker") => "Docker isn't installed. Get it from https://docs.docker.com/get-docker/".into(),
            _ => format!("{program} isn't installed"),
        })?;
        if let Some(mut stdin) = child.stdin.take() {
            // On its own thread: a program may print more than a pipe holds before it reads its input.
            std::thread::spawn(move || stdin.write_all(&input));
        }
        Ok(Running(child))
    }

    /// Runs docker in this terminal: the person types into it and sees what it says. Values go through the
    /// environment here too; into WSL by name, with WSLENV.
    pub fn interactive(&self, args: &[String], env: &BTreeMap<String, String>) -> Result<std::process::ExitStatus> {
        // Not `command()`: a program without a console window can't talk to this one.
        let mut c = match self {
            Self::Here => {
                let mut c = Command::new("docker");
                c.args(args);
                c
            }
            Self::Wsl(distribution) => {
                let mut script = "PATH=\"$PATH:$HOME/.local/bin\" exec docker".to_string();
                for arg in args {
                    script += &format!(" {}", quoted(arg));
                }
                let names: Vec<&str> = env.keys().map(String::as_str).filter(|n| !n.contains('.')).collect();
                let mut c = Command::new("wsl.exe");
                c.args(["-d", distribution, "--exec", "sh", "-c", &script]).current_dir(std::env::temp_dir());
                c.env("WSLENV", [names.join(":"), std::env::var("WSLENV").unwrap_or_default()].join(":").trim_matches(':'));
                c
            }
        };
        c.envs(env).stdin(Stdio::inherit()).stdout(Stdio::inherit()).stderr(Stdio::inherit());
        c.status().with_context(|| match self {
            Self::Wsl(_) => "WSL isn't installed".to_string(),
            Self::Here => "Docker isn't installed. Get it from https://docs.docker.com/get-docker/".into(),
        })
    }

    /// CPU and memory of running containers, by name, in one look.
    pub fn stats(&self, names: &[String]) -> Result<Vec<Usage>> {
        if names.is_empty() {
            return Ok(vec![]);
        }
        let mut args = vec!["stats".to_string(), "--no-stream".into(), "--format".into(), "{{json .}}".into()];
        args.extend(names.iter().cloned());
        Ok(self.run(&args)?.lines().filter_map(usage_of).collect())
    }

    pub fn run<S: AsRef<str>>(&self, args: &[S]) -> Result<String> {
        self.call(args, Call::default())
    }

    pub fn call<S: AsRef<str>>(&self, args: &[S], options: Call) -> Result<String> {
        let mut out = self.output("docker", args, &options)?;
        // A busy WSL sometimes ends a program before it began, without a word. Asking again changes nothing.
        let only_asks = args.first().is_some_and(|a| ["ps", "inspect"].contains(&a.as_ref()));
        for _ in 0..3 {
            if out.status.success() || !only_asks || !out.stderr.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
            out = self.output("docker", args, &options)?;
        }
        if !out.status.success() {
            let error = String::from_utf8_lossy(&out.stderr);
            if ["Cannot connect to the Docker daemon", "docker daemon is not running", "error during connect", "failed to connect to the docker API"].iter().any(|w| error.contains(w)) {
                bail!("Docker isn't running{}. Start it and try again.", if let Self::Wsl(d) = self { format!(" in {d}") } else { String::new() });
            }
            if error.contains("docker: not found") {
                bail!("Docker isn't installed in {}. Get it from https://docs.docker.com/get-docker/", self.name());
            }
            let error = if error.trim().is_empty() { format!("it ended without a word ({})", out.status) } else { error.trim().to_string() };
            bail!("docker {}: {error}", args.first().map_or("", AsRef::as_ref));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    }

    /// Both output streams of a container, oldest first.
    pub fn logs(&self, container: &str, lines: usize) -> Result<String> {
        let out = self.output("docker", &["logs", "--tail", &lines.to_string(), container], &Call::default())?;
        if !out.status.success() {
            bail!("no logs: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    }

    /// A path the way this Docker sees it: `C:\code` is `/mnt/c/code` inside WSL.
    pub fn path(&self, path: &Path) -> Result<String> {
        let text = path.to_str().context("a folder name isn't readable text")?;
        let Self::Wsl(distribution) = self else { return Ok(text.into()) };
        if let Some((in_distribution, rest)) = wsl_path(path) {
            if !in_distribution.eq_ignore_ascii_case(distribution) {
                bail!("{text} is in {in_distribution}, but this project runs in {distribution}");
            }
            return Ok(rest);
        }
        match text.split_once(':') {
            Some((drive, rest)) if drive.len() == 1 => Ok(format!("/mnt/{}{}", drive.to_lowercase(), rest.replace('\\', "/"))),
            _ => bail!("{text} can't be reached from WSL"),
        }
    }

    pub fn bind(&self, source: &Path, target: &str, read_only: bool) -> Result<String> {
        let source = self.path(source)?;
        for name in [source.as_str(), target] {
            if name.contains([',', '"']) {
                bail!("Docker can't use a folder or file with a comma or quote in its name: {name}");
            }
        }
        Ok(format!("type=bind,source={source},target={target}{}", if read_only { ",readonly" } else { "" }))
    }

    /// The real place of a folder, links followed, without Windows' own `\\?\` in front.
    pub fn real_path(&self, path: &Path) -> Result<PathBuf> {
        // Windows can't follow every link that Linux made, so Linux answers for its own files.
        if let (Self::Wsl(distribution), Some((_, inside))) = (self, wsl_path(path)) {
            let out = self.output("realpath", &["-e", "--", &inside], &Call::default())?;
            if !out.status.success() {
                bail!("no folder {inside}");
            }
            return Ok(from_wsl(distribution, String::from_utf8(out.stdout)?.trim_end_matches('\n')));
        }
        let real = path.canonicalize().with_context(|| format!("no folder {}", path.display()))?;
        let text = real.to_string_lossy();
        Ok(PathBuf::from(match text.strip_prefix(r"\\?\UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => text.trim_start_matches(r"\\?\").to_string(),
        }))
    }

    /// Every file of variables in a folder, relative to it, those of neighbouring apps in a monorepo included.
    pub fn env_files(&self, base: &Path) -> Result<Vec<String>> {
        let mut found = Vec::new();
        if let (Self::Wsl(_), Some((_, inside))) = (self, wsl_path(base)) {
            let mut args = vec![inside.as_str(), "-type", "d", "("];
            args.extend(SKIP.iter().flat_map(|name| ["-name", name, "-o"]));
            args.pop();
            args.extend([")", "-prune", "-o", "!", "-type", "d", "(", "-name", ".env.*", "-o", "-name", "*.env", "-o", "-name", ".envrc", ")", "-printf", "%P\\0"]);
            let out = self.output("find", &args, &Call::default())?;
            if !out.status.success() && out.stdout.is_empty() {
                bail!("{inside} can't be searched: {}", String::from_utf8_lossy(&out.stderr).trim());
            }
            found.extend(String::from_utf8_lossy(&out.stdout).split('\0').filter(|p| !p.is_empty()).map(String::from));
        } else {
            walk(base, base, &mut found);
        }
        found.retain(|path| is_env_file(path.rsplit('/').next().unwrap_or_default()));
        Ok(found)
    }

    /// Files the containers write into the source folder must stay the user's own.
    pub fn user(&self, #[allow(unused)] own: &Path) -> Option<String> {
        if let Self::Wsl(_) = self {
            let out = self.output("sh", &["-c", "echo $(id -u):$(id -g)"], &Call::default()).ok()?;
            return Some(String::from_utf8(out.stdout).ok()?.trim().to_string()).filter(|u| u.contains(':'));
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::MetadataExt;
            let m = std::fs::metadata(own).ok()?;
            Some(format!("{}:{}", m.uid(), m.gid()))
        }
        #[cfg(not(target_os = "linux"))]
        None
    }

    /// Ports in use inside WSL, which Windows doesn't always see.
    pub fn busy_ports(&self) -> Vec<u16> {
        if *self == Self::Here {
            return vec![];
        }
        let out = self.output("ss", &["-Hltn"], &Call::default()).map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        out.lines().filter_map(|l| l.split_whitespace().nth(3)?.rsplit(':').next()?.parse().ok()).collect()
    }

    pub fn containers(&self, project: Option<&str>) -> Result<Vec<Container>> {
        let filter = project.map_or("label=forge.project".to_string(), |p| format!("label=forge.project={p}"));
        let labels = ["project", "env", "role", "part", "ports", "until", "real", "limited"].map(|l| format!("{{{{.Label \"forge.{l}\"}}}}")).join("\t");
        let text = self.run(&["ps", "-a", "--filter", &filter, "--format", &format!("{{{{.Names}}}}\t{{{{.State}}}}\t{{{{.Status}}}}\t{labels}\t.")])?;
        Ok(text
            .lines()
            .filter_map(|line| {
                let f: Vec<&str> = line.split('\t').collect();
                (f.len() == 12).then(|| Container {
                    name: f[0].into(),
                    running: f[1] == "running",
                    status: f[2].into(),
                    project: f[3].into(),
                    env: f[4].into(),
                    role: f[5].into(),
                    part: f[6].into(),
                    ports: f[7].into(),
                    until: f[8].parse().ok(),
                    real: f[9] == "yes",
                    limited: f[10].into(),
                })
            })
            .collect())
    }

    pub fn remove(&self, names: &[String]) -> Result<()> {
        if names.is_empty() {
            return Ok(());
        }
        let mut args = vec!["rm".to_string(), "-f".into()];
        args.extend(names.iter().cloned());
        self.run(&args).map(|_| ())
    }
}

pub struct Running(pub std::process::Child);

impl Running {
    fn wait_with_output_of(self: &mut Running, program: &str) -> Result<Output> {
        let (mut out, mut err) = (self.0.stdout.take().context("output")?, self.0.stderr.take().context("output")?);
        let errors = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut err, &mut bytes).map(|_| bytes)
        });
        let mut stdout = Vec::new();
        std::io::Read::read_to_end(&mut out, &mut stdout)?;
        let stderr = errors.join().map_err(|_| anyhow::anyhow!("{program} couldn't be read"))??;
        Ok(Output { status: self.0.wait()?, stdout, stderr })
    }
}

fn is_env_file(name: &str) -> bool {
    (name.starts_with(".env.") || name.ends_with(".env") || name == ".envrc") && !["example", "sample", "template"].iter().any(|w| name.contains(w))
}

fn walk(base: &Path, folder: &Path, out: &mut Vec<String>) {
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().to_string();
        if file.file_type().is_ok_and(|t| t.is_dir()) {
            if !SKIP.contains(&name.as_str()) {
                walk(base, &file.path(), out);
            }
        } else if is_env_file(&name) && file.path().is_file() {
            out.extend(file.path().strip_prefix(base).ok().map(|p| p.to_string_lossy().replace('\\', "/")));
        }
    }
}

/// `\\wsl.localhost\Ubuntu\home\me` is `/home/me` in `Ubuntu`.
pub fn wsl_path(path: &Path) -> Option<(String, String)> {
    let text = path.to_str()?.replace('\\', "/");
    let rest = ["//wsl.localhost/", "//wsl$/"].iter().find_map(|p| text.get(..p.len()).filter(|start| start.eq_ignore_ascii_case(p)).map(|_| &text[p.len()..]))?;
    let (distribution, inside) = rest.split_once('/').unwrap_or((rest, ""));
    Some((distribution.into(), format!("/{inside}")))
}

pub fn from_wsl(distribution: &str, path: &str) -> PathBuf {
    PathBuf::from(format!(r"\\wsl.localhost\{distribution}{}", path.replace('/', r"\")))
}

/// The WSL distributions of this computer, the default one first. Docker's own are left out.
pub fn distributions() -> Vec<String> {
    if !cfg!(windows) {
        return vec![];
    }
    let out = command("wsl.exe").args(["-l", "-q"]).env("WSL_UTF8", "1").output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with("docker-desktop")).collect()).unwrap_or_default()
}

pub fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            out.push(if i <= chunk.len() { LETTERS[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

#[derive(Clone)]
pub struct Container {
    pub name: String,
    pub project: String,
    pub env: String,
    pub role: String,
    pub part: String,
    pub running: bool,
    pub status: String,
    /// `inside=outside` pairs, comma separated. Only on the pod.
    pub ports: String,
    pub until: Option<u64>,
    /// Started with a connection to real data. Only on the pod.
    pub real: bool,
    /// Why it was started with limits, or empty.
    pub limited: String,
}

/// What one container takes now.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct Usage {
    pub name: String,
    /// Percent of one processor: 250 is two and a half.
    pub cpu: f64,
    /// `120MiB / 2GiB`
    pub memory: String,
}

/// One line of `docker stats --format '{{json .}}'`.
pub fn usage_of(line: &str) -> Option<Usage> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let cpu = v["CPUPerc"].as_str()?.trim().trim_end_matches('%').parse().unwrap_or(0.0);
    Some(Usage { name: v["Name"].as_str()?.into(), cpu, memory: v["MemUsage"].as_str().unwrap_or_default().into() })
}

/// The shell lines that give the program after them these variables.
fn with_env<'a>(env: impl Iterator<Item = (&'a String, &'a String)>) -> String {
    let (mut script, mut start) = (String::new(), String::from("exec env"));
    for (name, value) in env {
        if name.contains('.') {
            // A shell can't hold such a name. Only Forge's own service settings have them, never a secret.
            start += &format!(" {}", quoted(&format!("{name}={value}")));
        } else {
            script += &format!("export {name}={}\n", quoted(value));
        }
    }
    script + &start
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn any_variable_name_reaches_a_program_in_wsl() {
        let env = std::collections::BTreeMap::from([("discovery.type".to_string(), "single-node".to_string()), ("KEY".into(), "it's $5".into())]);
        let out = Command::new("sh").args(["-c", &format!("{} env", with_env(env.iter()))]).output().unwrap();
        let out = String::from_utf8(out.stdout).unwrap();
        assert!(out.contains("discovery.type=single-node\n") && out.contains("KEY=it's $5\n"), "{out}");
    }

    #[test]
    fn windows_paths_are_found_inside_wsl() {
        let d = Docker::Wsl("Ubuntu".into());
        assert_eq!(d.path(Path::new(r"C:\Code\shop")).unwrap(), "/mnt/c/Code/shop");
        assert_eq!(d.path(Path::new(r"\\wsl.localhost\Ubuntu\home\me\shop")).unwrap(), "/home/me/shop");
        assert_eq!(d.path(Path::new(r"\\wsl$\ubuntu\home")).unwrap(), "/home");
        assert!(d.path(Path::new(r"\\wsl.localhost\Debian\home")).is_err());
        assert_eq!(from_wsl("Ubuntu", "/home/me"), PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me"));
    }

    #[test]
    fn usage_is_read_from_docker_stats() {
        let line = r#"{"BlockIO":"0B / 0B","CPUPerc":"152.31%","Container":"ab","ID":"ab","MemPerc":"6.10%","MemUsage":"125.1MiB / 2GiB","Name":"fg-shop.app.api","NetIO":"1kB / 0B","PIDs":"12"}"#;
        assert_eq!(usage_of(line), Some(Usage { name: "fg-shop.app.api".into(), cpu: 152.31, memory: "125.1MiB / 2GiB".into() }));
        assert_eq!(usage_of("--"), None);
    }

    #[test]
    fn scripts_travel_unchanged() {
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(base64("héllo".as_bytes()), "aMOpbGxv");
        assert_eq!(quoted("it's $HOME"), r"'it'\''s $HOME'");
    }
}
