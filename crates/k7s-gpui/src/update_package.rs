//! Signed updates for installed GPUI packages.

#[cfg(target_os = "macos")]
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use cargo_packager_updater::{Config, Update, UpdateFormat, UpdaterBuilder, semver::Version};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MANIFEST: &str = "https://github.com/s4njee/k7s/releases/latest/download/gpui-latest.json";
#[cfg(target_os = "macos")]
const BUNDLE_NAME: &str = "k7s GPUI.app";

#[derive(Clone)]
pub struct Package {
    executable: PathBuf,
    format: UpdateFormat,
    public_key: String,
}

impl Package {
    pub fn installed() -> Option<Self> {
        let public_key = option_env!("K7S_GPUI_UPDATE_PUBLIC_KEY")?.trim();
        if public_key.is_empty() {
            return None;
        }

        #[cfg(target_os = "linux")]
        let (executable, format) = {
            let image = PathBuf::from(std::env::var_os("APPIMAGE")?);
            if !image.is_absolute() || !image.is_file() || image.extension()? != "AppImage" {
                return None;
            }
            (image, UpdateFormat::AppImage)
        };
        #[cfg(target_os = "macos")]
        let (executable, format) = {
            let binary = std::env::current_exe().ok()?;
            app_bundle(&binary)?;
            (binary, UpdateFormat::App)
        };
        #[cfg(target_os = "windows")]
        let (executable, format) = (std::env::current_exe().ok()?, UpdateFormat::Nsis);

        Some(Self { executable, format, public_key: public_key.to_owned() })
    }

    pub fn check(&self) -> Result<Option<Update>, String> {
        let config = Config {
            endpoints: vec![MANIFEST.parse().map_err(|_| "Invalid update endpoint.")?],
            pubkey: self.public_key.clone(),
            ..Config::default()
        };
        let version = Version::parse(VERSION).map_err(|_| "Invalid application version.")?;
        let candidate = UpdaterBuilder::new(version, config)
            .executable_path(&self.executable)
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|error| error.to_string())?
            .check()
            .map_err(|error| error.to_string())?;
        let Some(mut update) = candidate else { return Ok(None) };
        if std::mem::discriminant(&update.format) != std::mem::discriminant(&self.format)
            || update.download_url.scheme() != "https"
        {
            return Err("The update does not match this installation.".into());
        }
        update.timeout = Some(Duration::from_secs(180));
        Ok(Some(update))
    }

    pub fn install(&self, update: &Update) -> Result<(), String> {
        let bytes = update.download().map_err(|error| error.to_string())?;
        #[cfg(target_os = "macos")]
        return install_macos(&self.executable, &update.version, &bytes).map_err(|error| error.to_string());
        #[cfg(not(target_os = "macos"))]
        update.install(bytes).map_err(|error| error.to_string())
    }

    #[cfg(not(windows))]
    pub fn restart(&self) -> std::io::Result<()> {
        #[cfg(target_os = "macos")]
        {
            let bundle = app_bundle(&self.executable)
                .ok_or_else(|| std::io::Error::other("The application bundle could not be located."))?;
            std::process::Command::new("/usr/bin/open").arg("-n").arg(bundle).spawn()?;
        }
        #[cfg(target_os = "linux")]
        std::process::Command::new(&self.executable).env_remove("APPIMAGE").env_remove("APPDIR").spawn()?;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn app_bundle(executable: &Path) -> Option<&Path> {
    let binaries = executable.parent().filter(|path| path.ends_with("MacOS"))?;
    let contents = binaries.parent().filter(|path| path.ends_with("Contents"))?;
    let bundle = contents.parent().filter(|path| path.extension().is_some_and(|suffix| suffix == "app"))?;
    Some(bundle)
}

#[cfg(target_os = "macos")]
fn install_macos(executable: &Path, version: &str, archive: &[u8]) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::io::{Error, ErrorKind};
    use std::os::unix::ffi::OsStrExt;

    let bundle = app_bundle(executable).ok_or_else(|| Error::other("Missing application bundle."))?;
    let parent = bundle.parent().ok_or_else(|| Error::other("Missing application directory."))?;
    let staging = tempfile::tempdir_in(parent)?;
    tar::Archive::new(flate2::read::GzDecoder::new(archive)).unpack(staging.path())?;
    let replacement = staging.path().join(BUNDLE_NAME);
    let metadata = plist::Value::from_file(replacement.join("Contents/Info.plist")).map_err(Error::other)?;
    let metadata =
        metadata.as_dictionary().ok_or_else(|| Error::new(ErrorKind::InvalidData, "Invalid app metadata."))?;
    let field = |name: &str| metadata.get(name).and_then(plist::Value::as_string);
    if field("CFBundleIdentifier") != Some("io.k7s.gpui")
        || field("CFBundleShortVersionString") != Some(version)
        || !replacement.join("Contents/MacOS/k7s-gpui").is_file()
    {
        return Err(Error::new(ErrorKind::InvalidData, "The signed bundle does not match this app or release."));
    }

    let installed = CString::new(bundle.as_os_str().as_bytes())?;
    let next = CString::new(replacement.as_os_str().as_bytes())?;
    // SAFETY: Both paths are owned NUL-terminated strings on the same volume.
    // The atomic swap leaves the original in the temporary directory on success.
    let result = unsafe {
        libc::renameatx_np(libc::AT_FDCWD, installed.as_ptr(), libc::AT_FDCWD, next.as_ptr(), libc::RENAME_SWAP)
    };
    if result == 0 { Ok(()) } else { Err(Error::last_os_error()) }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    #[ignore = "run with dev/gpui/verify-updater.sh to build a signed package"]
    fn signed_package_replaces_the_app_and_modified_package_does_not() {
        let fixture = PathBuf::from(std::env::var_os("K7S_GPUI_UPDATE_FIXTURE").unwrap());
        let signing_key = fs::read_to_string(fixture.join("fixture.key.pub")).unwrap();
        let artifact = fixture.join("packages").join(format!("{BUNDLE_NAME}.tar.gz"));
        let signature = fs::read_to_string(artifact.with_extension("gz.sig")).unwrap().trim().to_owned();
        let good_package = fs::read(&artifact).unwrap();
        let mut modified = good_package.clone();
        modified.push(0);
        let installed = fixture.join("installed").join(BUNDLE_NAME);
        let executable = installed.join("Contents/MacOS/k7s-gpui");
        fs::create_dir_all(executable.parent().unwrap()).unwrap();
        fs::write(&executable, "installed version").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let endpoint: cargo_packager_updater::url::Url = format!("{origin}/latest.json").parse().unwrap();
        let release = serde_json::json!({
            "version": "0.6.1",
            "format": "app",
            "signature": signature,
            "url": format!("{origin}/package")
        })
        .to_string();
        let server = std::thread::spawn(move || {
            let mut packages = [modified.as_slice(), good_package.as_slice()].into_iter();
            for connection in listener.incoming().take(4) {
                let mut socket = connection.unwrap();
                let mut request = String::new();
                let mut reader = BufReader::new(&mut socket);
                reader.read_line(&mut request).unwrap();
                let path = request.split_whitespace().nth(1).unwrap();
                let body = match path {
                    "/latest.json" => release.as_bytes(),
                    "/package" => packages.next().unwrap(),
                    _ => panic!("unexpected fixture request {path}"),
                };
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                }
                write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())
                    .unwrap();
                socket.write_all(body).unwrap();
            }
        });

        let package = Package { executable, format: UpdateFormat::App, public_key: signing_key.trim().to_owned() };
        let check = |current: &str| {
            let config =
                Config { endpoints: vec![endpoint.clone()], pubkey: package.public_key.clone(), ..Config::default() };
            UpdaterBuilder::new(current.parse().unwrap(), config)
                .executable_path(&package.executable)
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap()
                .check()
                .unwrap()
        };
        let update = check("0.6.0").unwrap();
        assert!(package.install(&update).unwrap_err().to_lowercase().contains("signature"));
        assert_eq!(fs::read_to_string(&package.executable).unwrap(), "installed version");
        package.install(&update).unwrap();
        assert_eq!(fs::read_to_string(&package.executable).unwrap(), "#!/bin/sh\nprintf '%s\\n' 0.6.1\n");
        assert!(check("0.6.1").is_none());
        server.join().unwrap();
    }
}
