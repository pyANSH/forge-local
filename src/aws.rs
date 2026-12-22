//! Real AWS environments: short-lived credentials from the computer's own sign-in, and importing saved `.env` texts.

use crate::docker::{Call, Docker};
use crate::model::{Store, Tunnel, slug};
use anyhow::{Context, Result, bail};
use serde_json::Value;

fn aws(d: &Docker, args: &[&str], profile: &str) -> Result<String> {
    let args = [args, &["--profile", profile, "--no-cli-pager"]].concat();
    let out = d.output("aws", &args, &Call::default()).context("the AWS command line isn't installed")?;
    if !out.status.success() {
        let error = String::from_utf8_lossy(&out.stderr);
        let lower = error.to_lowercase();
        if lower.contains("expired") || lower.contains("sso") || lower.contains("token") {
            bail!("the AWS sign-in for \"{profile}\" has ended. Run: aws sso login --profile {profile}");
        }
        bail!("aws {}: {}", args.first().unwrap_or(&""), error.trim());
    }
    Ok(String::from_utf8(out.stdout)?)
}

/// Credentials in the exact form that AWS libraries accept from a `credential_process`.
fn credentials(d: &Docker, profile: &str) -> Result<String> {
    aws(d, &["configure", "export-credentials", "--format", "process"], profile)
}

/// Fails with a plain message when the sign-in has ended.
pub fn check(d: &Docker, profile: &str) -> Result<()> {
    credentials(d, profile).map(|_| ())
}

/// Puts credentials into the pod. The apps' AWS libraries read them again when they expire, so writing newer ones
/// here is enough; nothing has to restart.
pub fn give(d: &Docker, pod: &str, profile: &str, region: &str, also_named: &[String]) -> Result<()> {
    let credentials = credentials(d, profile)?;
    let names: Vec<&str> = std::iter::once(profile).chain(also_named.iter().map(String::as_str)).collect();
    write(d, pod, "config", &config(&names, region, "credential_process = cat /aws/credentials.json"))?;
    write(d, pod, "credentials.json", &credentials)
}

/// Hands the pod newer credentials when the ones in it are about to end.
pub fn renew(store: &Store, project: &str, env_name: &str) -> Result<()> {
    let env = store.env(project, env_name)?;
    let Some(profile) = &env.aws_profile else { return Ok(()) };
    let mut named: Vec<String> = Vec::new();
    for (name, app) in &store.project(project)?.apps {
        named.extend(app.aws_profiles.iter().cloned().chain(env.values(&store.vault, name)?.remove("AWS_PROFILE")));
    }
    give(&store.docker(project)?, &crate::run::pod_name(project), profile, env.aws_region.as_deref().unwrap_or("us-east-1"), &named)
}

/// Stand-in keys for a local AWS, also under the profile names that an app's start command insists on.
pub fn give_local(d: &Docker, pod: &str, region: &str, named: &[String]) -> Result<()> {
    let names: Vec<&str> = named.iter().map(String::as_str).collect();
    write(d, pod, "config", &config(&names, region, "aws_access_key_id = test\naws_secret_access_key = test"))
}

fn config(names: &[&str], region: &str, keys: &str) -> String {
    let names: std::collections::BTreeSet<String> = names.iter().map(|n| format!("profile {n}")).chain(["default".into()]).collect();
    names.iter().map(|name| format!("[{name}]\nregion = {region}\n{keys}\n")).collect()
}

fn write(d: &Docker, pod: &str, file: &str, text: &str) -> Result<()> {
    let write = format!("umask 022; cat > /aws/{file}.new && mv /aws/{file}.new /aws/{file}");
    d.call(&["exec", "-i", pod, "sh", "-c", &write], Call { stdin: Some(text.as_bytes()), ..Default::default() }).map(|_| ())
}

pub const TUNNEL_IMAGE: &str = "forge-aws-tunnel:1";

/// Amazon publishes no image with the Session Manager plugin, so a small one is built once on this computer.
pub fn tunnel_image(d: &Docker) -> Result<()> {
    if d.run(&["image", "inspect", "--format", "ok", TUNNEL_IMAGE]).is_ok() {
        return Ok(());
    }
    let recipe = "FROM amazon/aws-cli:2.31.0\n\
        RUN a=$(uname -m) && [ \"$a\" = aarch64 ] && p=linux_arm64 || p=linux_64bit; \
        yum install -y -q https://s3.amazonaws.com/session-manager-downloads/plugin/latest/$p/session-manager-plugin.rpm && yum clean all\n";
    d.call(&["build", "-q", "-t", TUNNEL_IMAGE, "-"], Call { stdin: Some(recipe.as_bytes()), ..Default::default() }).context("building the AWS tunnel image")?;
    Ok(())
}

/// Reconnects when Session Manager closes an idle session.
pub fn tunnel_command(tunnel: &Tunnel) -> Result<String> {
    for (what, text) in [("target", &tunnel.target), ("host", &tunnel.host)] {
        if text.is_empty() || !text.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c)) {
            bail!("tunnel {what} \"{text}\" has characters that don't belong there");
        }
    }
    let parameters = format!("{{\"host\":[\"{}\"],\"portNumber\":[\"{}\"],\"localPortNumber\":[\"{}\"]}}", tunnel.host, tunnel.remote_port, tunnel.port);
    Ok(format!(
        "while true; do aws ssm start-session --target {} --document-name AWS-StartPortForwardingSessionToRemoteHost --parameters '{parameters}'; echo 'tunnel closed, reconnecting'; sleep 3; done",
        tunnel.target
    ))
}

pub struct Saved {
    pub env: String,
    pub app: String,
    pub text: String,
}

/// Secrets named `<prefix>/<environment parts…>/<app>`, each holding a whole `.env` text.
pub fn saved_envs(d: &Docker, prefix: &str, profile: &str, region: &str) -> Result<Vec<Saved>> {
    let filter = format!("Key=name,Values={prefix}");
    let listed: Value = serde_json::from_str(&aws(d, &["secretsmanager", "list-secrets", "--region", region, "--filters", &filter, "--output", "json"], profile)?)?;
    let mut out = Vec::new();
    for name in listed["SecretList"].as_array().into_iter().flatten().filter_map(|s| s["Name"].as_str()) {
        let Some((env, app)) = split(prefix, name) else { continue };
        let text = aws(d, &["secretsmanager", "get-secret-value", "--region", region, "--secret-id", name, "--query", "SecretString", "--output", "json"], profile)?;
        if let Ok(Value::String(text)) = serde_json::from_str(&text) {
            out.push(Saved { env, app, text });
        }
    }
    Ok(out)
}

fn split(prefix: &str, name: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = name.strip_prefix(prefix)?.trim_matches('/').split('/').collect();
    let (app, env) = parts.split_last()?;
    (!env.is_empty()).then(|| (slug(&env.join("-")), app.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_names_become_environments() {
        assert_eq!(split("acme/local-env/", "acme/local-env/nonprod/eu1/api"), Some(("nonprod-eu1".into(), "api".into())));
        assert_eq!(split("acme/local-env/", "acme/local-env/sandbox/api"), Some(("sandbox".into(), "api".into())));
        assert_eq!(split("acme/local-env/", "acme/local-env/api"), None);
    }

    #[test]
    fn a_tunnel_can_not_smuggle_shell_text() {
        let mut t = Tunnel { port: 5432, target: "i-0abc".into(), host: "db.example.com".into(), remote_port: 5432 };
        assert!(tunnel_command(&t).unwrap().contains("--target i-0abc"));
        t.host = "x'; rm -rf /".into();
        assert!(tunnel_command(&t).is_err());
    }
}
