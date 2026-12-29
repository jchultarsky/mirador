//! An explicit upgrade, handed back to whichever installer owns this copy.
//!
//! cargo-dist installs `mirador-update` beside release binaries, while
//! `cargo install mirador` installs only `mirador`. The dashboard cannot tell
//! those apart when it prints an update notice, so the stable entry point is
//! `mirador --update`: use the sibling updater when it exists, otherwise ask
//! Cargo whether it owns this executable and hand the install back to it.
//!
//! Windows adds one constraint. Neither updater can replace an executable that
//! is still running, so this process renames itself aside before waiting for
//! the updater. The next launch removes that old image after Windows releases
//! it. Unix permits replacing a running executable and needs no handoff.

#[cfg(windows)]
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

#[derive(Debug, PartialEq, Eq)]
enum Method {
    Installer(PathBuf),
    Cargo { root: PathBuf },
}

/// Update this installation and wait for the owning installer to finish.
pub fn run() -> Result<()> {
    let current =
        resolve(std::env::current_exe().context("finding the running mirador executable")?);
    let method = method(&current)?;

    #[cfg(windows)]
    {
        run_on_windows(&current, &method)
    }

    #[cfg(not(windows))]
    execute(&method)
}

/// Remove the executable a successful Windows update left behind.
///
/// Best-effort on purpose: failing to clean yesterday's binary must not stop
/// today's dashboard from opening. A later `--update` reports the failure
/// before it moves anything.
pub fn cleanup_stale() {
    #[cfg(windows)]
    if let Ok(current) = std::env::current_exe() {
        let _ = std::fs::remove_file(backup_path(&resolve(current)));
    }
}

/// The file behind a symlink, since that is the copy an updater has to replace.
///
/// Linux already reports the real file as the running executable. macOS reports
/// the link, so a link in `/usr/local/bin` to a source checkout's build looked
/// like a Cargo installation at `/usr/local`. A path that is not a link is left
/// alone, because resolving one on Windows rewrites it in the `\\?\` form.
fn resolve(current: PathBuf) -> PathBuf {
    if current.is_symlink() {
        std::fs::canonicalize(&current).unwrap_or(current)
    } else {
        current
    }
}

fn method(current: &Path) -> Result<Method> {
    let updater = current.with_file_name(format!("mirador-update{}", std::env::consts::EXE_SUFFIX));
    if updater
        .try_exists()
        .with_context(|| format!("checking for {}", updater.display()))?
    {
        return Ok(Method::Installer(updater));
    }

    let root = cargo_root(current).ok_or_else(|| {
        anyhow::anyhow!(
            "this copy has no installer updater beside it and is not in a Cargo bin directory.\n\n\
             Re-run mirador's installer, or update it with the package manager or source \
             checkout that put {} here.",
            current.display()
        )
    })?;
    // Asked before Cargo is, because `cargo install --list` creates this file
    // when it is missing: it fails in a root the reader cannot write, and
    // leaves an empty receipt behind in one they can.
    let receipt = root.join(".crates.toml");
    if !receipt
        .try_exists()
        .with_context(|| format!("checking for {}", receipt.display()))?
    {
        return Err(not_from_crates_io(current));
    }
    let output = Command::new("cargo")
        .args(["install", "--list", "--root"])
        .arg(&root)
        .output()
        .with_context(|| {
            format!(
                "this looks like a Cargo installation at {}, but `cargo` could not be started",
                root.display()
            )
        })?;
    if !output.status.success() {
        anyhow::bail!(
            "Cargo could not inspect the installation at {} ({}).\n\n{}",
            root.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let installed = String::from_utf8_lossy(&output.stdout);
    if !crates_io_owns_mirador(&installed) {
        return Err(not_from_crates_io(current));
    }

    Ok(Method::Cargo { root })
}

fn not_from_crates_io(current: &Path) -> anyhow::Error {
    anyhow::anyhow!(
        "this copy has no installer updater, and Cargo does not record it as a crates.io install.\n\n\
         Update it with the package manager or source checkout that put {} here.",
        current.display()
    )
}

fn cargo_root(current: &Path) -> Option<PathBuf> {
    let bin = current.parent()?;
    if !bin
        .file_name()?
        .to_string_lossy()
        .eq_ignore_ascii_case("bin")
    {
        return None;
    }
    bin.parent().map(Path::to_path_buf)
}

/// A registry install has no source in parentheses; path and git installs do.
fn crates_io_owns_mirador(installed: &str) -> bool {
    installed.lines().any(|line| {
        line.strip_prefix("mirador v")
            .is_some_and(|rest| rest.ends_with(':') && !rest.contains(" ("))
    })
}

fn execute(method: &Method) -> Result<()> {
    let mut command = match method {
        Method::Installer(updater) => {
            println!("Updating this installer-managed copy.");
            Command::new(updater)
        }
        Method::Cargo { root } => {
            println!("Updating this Cargo installation.");
            let mut cargo = Command::new("cargo");
            cargo
                .args(["install", "mirador", "--locked", "--root"])
                .arg(root)
                .args(["--bin", "mirador"]);
            cargo
        }
    };

    let status = command.status().context("starting the updater")?;
    if !status.success() {
        anyhow::bail!("the updater exited with {status}");
    }
    Ok(())
}

#[cfg(windows)]
fn run_on_windows(current: &Path, method: &Method) -> Result<()> {
    let mut moved = MovedExecutable::new(current)?;
    match execute(method) {
        Ok(()) => {
            if current
                .try_exists()
                .with_context(|| format!("checking for updated {}", current.display()))?
            {
                moved.keep();
            } else {
                // The installer updater returns success when this version is
                // already current. In that case it writes nothing, so put the
                // unchanged executable straight back.
                moved.restore()?;
            }
            Ok(())
        }
        Err(update_error) => {
            moved
                .restore()
                .with_context(|| format!("the update failed ({update_error:#})"))?;
            Err(update_error)
        }
    }
}

#[cfg(windows)]
fn backup_path(current: &Path) -> PathBuf {
    let mut name = current
        .file_stem()
        .map_or_else(|| OsString::from("mirador"), OsString::from);
    name.push("-update-old");
    if let Some(extension) = current.extension() {
        name.push(".");
        name.push(extension);
    }
    current.with_file_name(name)
}

/// A running Windows image can be renamed but not deleted or overwritten.
#[cfg(windows)]
struct MovedExecutable {
    original: PathBuf,
    backup: PathBuf,
    settled: bool,
}

#[cfg(windows)]
impl MovedExecutable {
    fn new(current: &Path) -> Result<Self> {
        let backup = backup_path(current);
        match std::fs::remove_file(&backup) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("removing the previous update copy at {}", backup.display())
                });
            }
        }
        std::fs::rename(current, &backup).with_context(|| {
            format!(
                "moving the running executable aside from {} to {}",
                current.display(),
                backup.display()
            )
        })?;
        Ok(Self {
            original: current.to_path_buf(),
            backup,
            settled: false,
        })
    }

    fn restore(&mut self) -> Result<()> {
        if self.original.try_exists()? {
            self.settled = true;
            anyhow::bail!(
                "the updater wrote {}, so the previous executable was kept at {} instead of overwriting it",
                self.original.display(),
                self.backup.display()
            );
        }
        std::fs::rename(&self.backup, &self.original).with_context(|| {
            format!(
                "restoring {} from {}",
                self.original.display(),
                self.backup.display()
            )
        })?;
        self.settled = true;
        Ok(())
    }

    fn keep(&mut self) {
        self.settled = true;
    }
}

#[cfg(windows)]
impl Drop for MovedExecutable {
    fn drop(&mut self) {
        if !self.settled && !self.original.exists() {
            let _ = std::fs::rename(&self.backup, &self.original);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testing::TempDir;

    #[test]
    fn cargo_root_is_the_parent_of_a_bin_directory() {
        assert_eq!(
            cargo_root(Path::new("/opt/mirador/bin/mirador")),
            Some(PathBuf::from("/opt/mirador"))
        );
        assert_eq!(cargo_root(Path::new("/opt/mirador/debug/mirador")), None);
    }

    #[test]
    fn only_a_crates_io_install_is_claimed_by_cargo() {
        assert!(crates_io_owns_mirador(
            "other v1.0.0:\n    other\nmirador v1.4.1:\n    mirador.exe\n"
        ));
        assert!(!crates_io_owns_mirador(
            "mirador v1.4.1 (C:\\src\\mirador):\n    mirador.exe\n"
        ));
        assert!(!crates_io_owns_mirador(
            "mirador v1.4.1 (https://github.com/example/mirador):\n    mirador\n"
        ));
        assert!(!crates_io_owns_mirador("some-mirador v1.4.1:\n"));
    }

    #[test]
    fn a_sibling_updater_wins_without_a_cargo_receipt() {
        let dir = TempDir::new("upgrade-method");
        let current = dir.join(if cfg!(windows) {
            "mirador.exe"
        } else {
            "mirador"
        });
        let updater = current.with_file_name(if cfg!(windows) {
            "mirador-update.exe"
        } else {
            "mirador-update"
        });
        std::fs::write(&updater, b"updater").unwrap();

        assert_eq!(method(&current).unwrap(), Method::Installer(updater));
    }

    #[test]
    fn a_bin_directory_without_a_cargo_receipt_is_not_a_cargo_install() {
        let dir = TempDir::new("upgrade-no-receipt");
        let bin = dir.join("bin");
        std::fs::create_dir(&bin).unwrap();

        let error = method(&bin.join("mirador")).unwrap_err().to_string();
        assert!(error.contains("does not record it"), "{error}");
        // Asking Cargo would have created one.
        assert!(!dir.join(".crates.toml").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_a_bin_directory_is_judged_by_the_file_it_points_at() {
        let dir = TempDir::new("upgrade-link");
        let build = dir.join("checkout");
        let bin = dir.join("bin");
        std::fs::create_dir(&build).unwrap();
        std::fs::create_dir(&bin).unwrap();
        let real = build.join("mirador");
        std::fs::write(&real, b"mirador").unwrap();
        let link = bin.join("mirador");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let resolved = resolve(link);
        assert_eq!(resolved, std::fs::canonicalize(&real).unwrap());
        let error = method(&resolved).unwrap_err().to_string();
        assert!(error.contains("not in a Cargo bin directory"), "{error}");
        assert!(error.contains("checkout"), "{error}");
        // A file that is not a link keeps the path it was given.
        assert_eq!(resolve(real.clone()), real);
    }

    #[cfg(windows)]
    mod windows {
        use super::*;

        fn executable(name: &str) -> (PathBuf, TempDir) {
            let dir = TempDir::new(&format!("upgrade-{name}"));
            let path = dir.join("mirador.exe");
            std::fs::write(&path, b"old").unwrap();
            (path, dir)
        }

        #[test]
        fn a_moved_executable_can_be_restored_after_failure() {
            let (current, _guard) = executable("restore");
            let backup = backup_path(&current);
            let mut moved = MovedExecutable::new(&current).unwrap();
            assert!(!current.exists());
            assert!(backup.exists());

            moved.restore().unwrap();
            assert_eq!(std::fs::read(&current).unwrap(), b"old");
            assert!(!backup.exists());
        }

        #[test]
        fn a_failed_updater_restores_the_running_executable() {
            let (current, guard) = executable("failed-command");
            let method = Method::Installer(guard.join("missing-updater.exe"));

            let error = run_on_windows(&current, &method).unwrap_err();
            assert!(error.to_string().contains("starting the updater"));
            assert_eq!(std::fs::read(&current).unwrap(), b"old");
            assert!(!backup_path(&current).exists());
        }

        #[test]
        fn a_successful_replacement_leaves_the_old_image_for_next_launch() {
            let (current, _guard) = executable("replace");
            let backup = backup_path(&current);
            let mut moved = MovedExecutable::new(&current).unwrap();
            std::fs::write(&current, b"new").unwrap();
            moved.keep();
            drop(moved);

            assert_eq!(std::fs::read(&current).unwrap(), b"new");
            assert_eq!(std::fs::read(&backup).unwrap(), b"old");
            std::fs::remove_file(&backup).unwrap();
            assert!(!backup.exists());
        }
    }
}
