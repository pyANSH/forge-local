//! Moves what an older Forge inside WSL remembered into the one on Windows, so a computer has a single Forge.

use crate::docker::{Call, Docker, from_wsl};
use crate::model::{Env, State, Store};
use crate::vault::Vault;
use anyhow::{Context, Result, bail};

/// Whether an older Forge with projects is in this distribution.
pub fn exists_in(distribution: &str) -> bool {
    let look = "test -s \"${XDG_DATA_HOME:-$HOME/.local/share}/forge/state.json\"";
    Docker::Wsl(distribution.into()).output("sh", &["-c", look], &Call::default()).is_ok_and(|o| o.status.success())
}

/// Its values are sealed again with the key of this Forge. The old copies are deleted after the new ones were read back.
pub fn from_distribution(store: &mut Store, distribution: &str) -> Result<Vec<String>> {
    let d = Docker::Wsl(distribution.into());
    let sh = |script: &str| -> Result<String> {
        let out = d.output("sh", &["-c", script], &Call::default())?;
        if !out.status.success() {
            bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(String::from_utf8(out.stdout)?)
    };
    let folder = "${XDG_DATA_HOME:-$HOME/.local/share}/forge";
    let text = sh(&format!("cat \"{folder}/state.json\"")).context("no older Forge there")?;
    let old: State = serde_json::from_str(&text).context("its state.json is damaged")?;
    let key = sh(&format!("cat \"{folder}/vault.key\"")).context("its key is in a keychain; bring its variables over by hand")?;
    let old_vault = Vault::with_key(key.trim())?;
    let names: Vec<String> = old.projects.keys().cloned().collect();
    if let Some(twice) = names.iter().find(|n| store.state.projects.contains_key(*n)) {
        bail!("there is a project \"{twice}\" here already");
    }
    let mut projects = old.projects;
    let mut values = Vec::new();
    for (name, p) in projects.iter_mut() {
        if !p.tailnet.is_empty() {
            bail!("a project there is still shared on Tailscale. Stop that first: forge unshare <project>");
        }
        p.place = d.name();
        p.root = from_wsl(distribution, p.root.to_str().context("folder")?);
        for (path, file) in &mut p.vaulted {
            let place = crate::model::Vaulted::place(name, path);
            file.sealed = store.vault.seal(&old_vault.unseal(&file.sealed, &place)?, &place)?;
        }
        for env in p.envs.values_mut() {
            let apps: Vec<String> = env.vars.keys().cloned().collect();
            for app in apps {
                for (name, value) in env.own_values(&old_vault, &app)? {
                    env.set(&store.vault, &app, &name, &value)?;
                    values.push((env.id.clone(), app.clone(), name, value));
                }
            }
        }
    }
    store.change(|s, _| {
        s.projects.extend(projects);
        Ok(())
    })?;
    let envs: Vec<&Env> = store.state.projects.values().flat_map(|p| p.envs.values()).collect();
    for (id, app, name, value) in &values {
        let env = envs.iter().find(|e| e.id == *id).context("an environment is missing")?;
        if env.own_values(&store.vault, app)?.get(name) != Some(value) {
            bail!("{name} didn't arrive. The older Forge was left as it was.");
        }
    }
    sh(&format!("rm -f \"{folder}/state.json\" \"{folder}/vault.key\""))?;
    Ok(names)
}

/// Makes `forge` in a WSL terminal, and for the agents there, the one on Windows.
pub fn connect_terminal(distribution: &str) -> Result<()> {
    let program = crate::keep::program()?;
    let d = Docker::Wsl(distribution.into());
    let script = format!("#!/bin/sh\n# Forge itself is installed on Windows.\nexport WSLENV=\"WSL_DISTRO_NAME:FORGE_HOME/p:FORGE_PORT:$WSLENV\"\nexec '{}' \"$@\"\n", d.path(&program)?);
    let write = "mkdir -p ~/.local/bin && cat > ~/.local/bin/.forge-new && chmod 755 ~/.local/bin/.forge-new && mv ~/.local/bin/.forge-new ~/.local/bin/forge";
    let out = d.output("sh", &["-c", write], &Call { stdin: Some(script.as_bytes()), ..Default::default() })?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}
