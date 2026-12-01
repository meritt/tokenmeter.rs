use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::{env, fs};

use serde_json::{Value, json};

const USAGE: &str = "usage: cargo xtask header [--check] | corpus [--check] | wasm | xcframework | dist [<dir>] | pin [--check] [<dir>]";

const NAME: &str = "tokenmeter";

const NPM: &str = "@meritt/tokenmeter-wasm";

const PRODUCT: &str = "TokenMeter";

const SWIFT_PACKAGE_IDENTITY: &str = "tokenmeter.rs";

const BINARYEN: &str = "133";

const WASM_OPT_FLAGS: [&str; 3] = ["-O3", "--strip-debug", "--strip-producers"];

const MACOS: &str = "27.0";

const SOURCE_DATE_EPOCH: u64 = 946_684_800;

const APPLE_TARGETS: [&str; 2] = ["aarch64-apple-darwin", "x86_64-apple-darwin"];

const CORPUS: &str = "testdata/o200k.tsv";

const CORPUS_PIN: &str = "testdata/o200k.sha256";

const CORPUS_SCRIPT: &str = "testdata/o200k.py";

const LICENSE: &str = "LICENSE";

const TABLE: &str = "crates/tokenmeter-core/data/o200k_base.tiktoken";

type Result<T = ()> = std::result::Result<T, String>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["header"] => header(false),
        ["header", "--check"] => header(true),
        ["corpus"] => corpus(false),
        ["corpus", "--check"] => corpus(true),
        ["wasm"] => Workspace::load().and_then(|ws| wasm(&ws, &root().join("packages/npm/dist"))),
        ["xcframework"] => Workspace::load().and_then(|ws| {
            let temp = ws.staging()?;
            xcframework(&ws, temp.path(), &root().join(format!("packages/swift/{PRODUCT}FFI.xcframework")))
        }),
        ["dist"] => dist(None),
        ["dist", dir] => dist(Some(Path::new(dir))),
        ["pin"] => pin(false, None),
        ["pin", "--check"] => pin(true, None),
        ["pin", "--check", dir] => pin(true, Some(Path::new(dir))),
        ["pin", dir] => pin(false, Some(Path::new(dir))),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

fn header(check: bool) -> Result {
    let ffi = root().join(format!("crates/{NAME}-ffi"));
    let path = ffi.join(format!("include/{NAME}.h"));
    let config = cbindgen::Config::from_file(ffi.join("cbindgen.toml"))?;
    let bindings = cbindgen::Builder::new()
        .with_crate(&ffi)
        .with_config(config)
        .generate()
        .map_err(|e| format!("cbindgen: {e}"))?;
    if check {
        let mut fresh = Vec::new();
        bindings.write(&mut fresh);
        if fs::read(&path).map_err(at(path.display()))? != fresh {
            return Err(format!("{} is stale: run `cargo xtask header`", path.display()));
        }
    } else {
        bindings.write_to_file(&path);
    }
    Ok(())
}

fn corpus(check: bool) -> Result {
    let root = root();
    let pin = root.join(CORPUS_PIN);
    let pinned = fs::read_to_string(&pin).map_err(at(pin.display()))?;
    let tiktoken = pinned
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("tiktoken "))
        .ok_or_else(|| format!("{} must start with `tiktoken <version>`", pin.display()))?;
    if !check {
        run(Command::new("uv")
            .args(["run", "--quiet", "--no-project", "--with", &format!("tiktoken=={tiktoken}"), "python", "-I"])
            .args([CORPUS_SCRIPT, TABLE, CORPUS])
            .current_dir(&root))?;
    }

    let name = Path::new(CORPUS).file_name().and_then(|name| name.to_str()).ok_or("corpus has no file name")?;
    let sum = sha256(&root.join(CORPUS))?;
    let wanted = format!("tiktoken {tiktoken}\n{sum}  {name}\n");
    if !check {
        return write(&pin, &wanted);
    }
    if pinned != wanted {
        return Err(format!("{CORPUS} does not match {CORPUS_PIN}: run `cargo xtask corpus`"));
    }
    Ok(())
}

fn wasm(ws: &Workspace, out: &Path) -> Result {
    let version = &ws.version;
    let pkg = root().join("packages/npm");
    let manifest = pkg.join("package.json");
    let npm: Value = serde_json::from_slice(&fs::read(&manifest).map_err(at(manifest.display()))?)
        .map_err(at(manifest.display()))?;
    if npm["version"] != version.as_str() {
        return Err(format!("{} has version {}, Cargo.toml {version}", manifest.display(), npm["version"]));
    }

    let opt = env::var_os("WASM_OPT").map_or_else(|| PathBuf::from("wasm-opt"), PathBuf::from);
    let found = capture(Command::new(&opt).arg("--version"))?;
    if found != format!("wasm-opt version {BINARYEN}") && !found.starts_with(&format!("wasm-opt version {BINARYEN} ")) {
        return Err(format!("{} is {found}, the package is built with binaryen {BINARYEN}", opt.display()));
    }

    run(&mut ws.release_build(&["wasm32-unknown-unknown"])?)?;
    fresh_dir(out)?;
    run(Command::new(&opt)
        .args(WASM_OPT_FLAGS)
        .arg(ws.target.join(format!("wasm32-unknown-unknown/release/{NAME}_ffi.wasm")))
        .arg("-o")
        .arg(out.join(format!("{NAME}.wasm"))))?;
    copy(&manifest, &out.join("package.json"))?;
    copy(&root().join(LICENSE), &out.join(LICENSE))?;
    let source = pkg.join(format!("{NAME}.js"));
    let module = fs::read_to_string(&source).map_err(at(source.display()))?;
    let mark = "const VERSION = '@VERSION@';";
    if module.matches(mark).count() != 1 {
        return Err(format!("{} must hold `{mark}` once", source.display()));
    }
    write(&out.join(format!("{NAME}.js")), &module.replace(mark, &format!("const VERSION = '{version}';")))
}

fn xcframework(ws: &Workspace, stage: &Path, framework: &Path) -> Result {
    let root = root();
    let expected_xcode = format!("Xcode {}", include_str!("../../.xcode-version").trim());
    let found = capture(Command::new("xcodebuild").arg("-version"))?;
    if found.lines().next() != Some(&expected_xcode) {
        return Err(format!("XCFramework needs {expected_xcode}, selected {found}"));
    }
    let source = root.join("packages/swift/Sources/TokenMeter/TokenMeter.swift");
    let expected = format!("public static let version = \"{}\"", ws.version);
    if !fs::read_to_string(&source).map_err(at(source.display()))?.lines().any(|line| line.trim() == expected) {
        return Err(format!("{} must declare {expected}", source.display()));
    }
    header(true)?;
    run(ws.release_build(&APPLE_TARGETS)?.env("MACOSX_DEPLOYMENT_TARGET", MACOS))?;
    let libraries = APPLE_TARGETS.map(|target| ws.target.join(format!("{target}/release/lib{NAME}_ffi.a")));

    let work = stage.join("xcframework");
    let headers = work.join(format!("include/{PRODUCT}FFI"));
    let include = root.join(format!("crates/{NAME}-ffi/include"));
    for file in [format!("{NAME}.h"), "module.modulemap".to_owned()] {
        copy(&include.join(&file), &headers.join(&file))?;
    }
    let library = work.join(format!("lib{NAME}_ffi.a"));
    run(Command::new("lipo").arg("-create").args(&libraries).arg("-output").arg(&library))?;

    if framework.exists() {
        fs::remove_dir_all(framework).map_err(at(framework.display()))?;
    }
    run(Command::new("xcodebuild")
        .arg("-create-xcframework")
        .arg("-library")
        .arg(&library)
        .arg("-headers")
        .arg(work.join("include"))
        .arg("-output")
        .arg(framework))?;
    copy(&root.join(LICENSE), &framework.join(LICENSE))
}

fn swift_archive(ws: &Workspace, stage: &Path, archive: &Path) -> Result {
    let framework = stage.join(format!("{PRODUCT}FFI.xcframework"));
    xcframework(ws, stage, &framework)?;
    zip(&framework, archive)?;
    check_swift(stage, archive)
}

fn swift_checksum(archive: &Path) -> Result<String> {
    let checksum = capture(Command::new("swift").args(["package", "compute-checksum"]).arg(archive))?;
    if checksum != sha256(archive)? {
        return Err(format!("{}: SHA-256 differs from SwiftPM checksum", archive.display()));
    }
    Ok(checksum)
}

fn sha256(path: &Path) -> Result<String> {
    let file = fs::File::open(path).map_err(at(path.display()))?;
    let sum = capture(Command::new("shasum").args(["-a", "256"]).stdin(file))?;
    sum.split_whitespace().next().map(str::to_owned).ok_or_else(|| "shasum printed nothing".to_owned())
}

fn dist(dir: Option<&Path>) -> Result {
    let ws = Workspace::load()?;
    let version = &ws.version;
    let dest = match dir {
        Some(dir) => std::path::absolute(dir).map_err(at(dir.display()))?,
        None => ws.dist_dir(),
    };
    if dest.exists() && fs::read_dir(&dest).map_err(at(dest.display()))?.next().is_some() {
        return Err(format!("{} is not empty", dest.display()));
    }
    let temp = ws.staging()?;
    let stage = temp.path();
    let out = stage.join("release");
    fresh_dir(&out)?;

    let staged = stage.join("npm");
    wasm(&ws, &staged)?;

    let npm = format!("{NAME}-v{version}-npm.tgz");
    let xcf = ws.swift_archive_name();
    run(Command::new("pnpm").args(["pack", "--out"]).arg(out.join(&npm)).current_dir(&staged))?;
    check_npm(stage, &out.join(&npm))?;
    swift_archive(&ws, stage, &out.join(&xcf))?;

    let npm_sha256 = sha256(&out.join(&npm))?;
    let checksum = swift_checksum(&out.join(&xcf))?;
    write(&out.join("SHA256SUMS"), &format!("{npm_sha256}  {npm}\n{checksum}  {xcf}\n"))?;
    let size = |name: &str| fs::metadata(out.join(name)).map(|m| m.len()).map_err(at(out.join(name).display()));
    let git = |args: &[&str]| capture(Command::new("git").args(args).current_dir(root()));

    let files = json!([
        {
            "name": npm,
            "product": "npm",
            "package": NPM,
            "size": size(&npm)?,
            "sha256": npm_sha256,
        },
        {
            "name": xcf,
            "product": "xcframework",
            "module": format!("{PRODUCT}FFI"),
            "targets": APPLE_TARGETS,
            "macos": MACOS,
            "header": format!("{NAME}.h"),
            "size": size(&xcf)?,
            "sha256": checksum,
            "swiftpm_checksum": checksum,
        },
    ]);
    let tools = json!({
        "rustc": capture(rustc().arg("-V"))?,
        "binaryen": BINARYEN,
        "xcode": capture(Command::new("xcodebuild").arg("-version"))?.lines().next().unwrap_or_default(),
        "node": capture(Command::new("node").arg("--version"))?,
        "pnpm": capture(Command::new("pnpm").arg("--version").current_dir(&staged))?,
    });
    let manifest = json!({
        "name": NAME,
        "version": version,
        "commit": git(&["rev-parse", "HEAD"])?,
        "dirty": !git(&["status", "--porcelain"])?.is_empty(),
        "files": files,
        "tools": tools,
    });
    let manifest = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    write(&out.join("release-manifest.json"), &format!("{manifest}\n"))?;

    copy(&out, &dest)?;
    println!("{}", dest.display());
    Ok(())
}

fn check_npm(stage: &Path, tgz: &Path) -> Result {
    let consumer = stage.join("consumer/npm");
    write(&consumer.join("package.json"), "{ \"private\": true, \"type\": \"module\" }\n")?;
    run(Command::new("pnpm").args(["add", "--offline", "--ignore-scripts"]).arg(tgz).current_dir(&consumer))?;
    check_license(&consumer.join("node_modules").join(NPM))?;
    run(Command::new("node")
        .args(["--test", "packages/npm/test/"])
        .env(format!("{}_PACKAGE", NAME.to_uppercase()), &consumer)
        .current_dir(root()))
}

fn check_swift(stage: &Path, zip: &Path) -> Result {
    let root = root();
    let consumer = stage.join("consumer/swift");
    let package = consumer.join(SWIFT_PACKAGE_IDENTITY);
    copy(&root.join("Package.swift"), &package.join("Package.swift"))?;
    for item in ["Sources", "Tests"] {
        copy(&root.join("packages/swift").join(item), &package.join("packages/swift").join(item))?;
    }
    run(Command::new("ditto").args(["-x", "-k"]).arg(zip).arg(package.join("packages/swift")))?;
    let framework = package.join(format!("packages/swift/{PRODUCT}FFI.xcframework"));
    check_license(&framework)?;
    let library = framework.join(format!("macos-arm64_x86_64/lib{NAME}_ffi.a"));
    let archs = capture(Command::new("lipo").arg("-archs").arg(&library))?;
    let mut slices: Vec<_> = archs.split_whitespace().collect();
    slices.sort_unstable();
    if slices != ["arm64", "x86_64"] {
        return Err(format!("{}: expected arm64 and x86_64, found {archs}", library.display()));
    }
    run(Command::new("swift")
        .arg("test")
        .arg("--package-path")
        .arg(&package)
        .env(format!("{}_CORPUS", NAME.to_uppercase()), root.join(CORPUS)))?;

    let app = consumer.join("app");
    write(
        &app.join("Package.swift"),
        &format!(
            "// swift-tools-version: 6.4\n\
             import PackageDescription\n\n\
             let package = Package(\n\
             \x20   name: \"App\",\n\
             \x20   platforms: [.macOS(\"{MACOS}\")],\n\
             \x20   dependencies: [.package(path: \"../{SWIFT_PACKAGE_IDENTITY}\")],\n\
             \x20   targets: [.executableTarget(name: \"App\", dependencies: [.product(name: \"{PRODUCT}\", package: \"{SWIFT_PACKAGE_IDENTITY}\")])]\n\
             )\n"
        ),
    )?;
    copy(&root.join("packages/swift/Tests/consumer.swift"), &app.join("Sources/App/main.swift"))?;
    run(Command::new("swift").arg("run").arg("--package-path").arg(&app))
}

const RELEASE_LINE: &str = "let release: (url: String, checksum: String)? = ";

fn pin(check: bool, dir: Option<&Path>) -> Result {
    let ws = Workspace::load()?;
    let name = ws.swift_archive_name();
    let temp;
    let archive = match dir {
        Some(path) if path.is_dir() => path.join(&name),
        Some(path) => path.to_owned(),
        None if check => ws.dist_dir().join(&name),
        None => {
            temp = ws.staging()?;
            let stage = temp.path();
            let archive = stage.join(&name);
            swift_archive(&ws, stage, &archive)?;
            archive
        }
    };
    if archive.file_name().and_then(|file| file.to_str()) != Some(&name) || !archive.is_file() {
        return Err(format!("{}: expected the Swift archive {name}", archive.display()));
    }
    let checksum = swift_checksum(&archive)?;
    let path = root().join("Package.swift");
    let swift = fs::read_to_string(&path).map_err(at(path.display()))?;
    let lines: Vec<&str> = swift.lines().filter(|line| line.starts_with(RELEASE_LINE)).collect();
    let [current] = lines.as_slice() else {
        return Err(format!("Package.swift must hold one line starting `{RELEASE_LINE}`"));
    };
    let wanted = format!(
        "{RELEASE_LINE}(url: \"{}/releases/download/v{}/{name}\", checksum: \"{checksum}\")",
        ws.repository, ws.version
    );
    if check {
        if *current != wanted {
            return Err(format!("Package.swift does not name {name} of {}: run `cargo xtask pin`", archive.display()));
        }
        return Ok(());
    }
    write(&path, &swift.replacen(current, &wanted, 1))?;
    println!("Package.swift names {name} {checksum}");
    Ok(())
}

fn zip(item: &Path, to: &Path) -> Result {
    let parent = item.parent().ok_or_else(|| format!("{} has no parent", item.display()))?;
    let name = item.file_name().ok_or_else(|| format!("{} has no name", item.display()))?;
    let mut entries = Vec::new();
    normalize(item, Path::new(name), &mut entries)?;
    entries.sort();
    run(Command::new("zip").args(["-X", "-D", "-q"]).arg(to).args(entries).current_dir(parent).env("TZ", "UTC"))
}

fn normalize(path: &Path, relative: &Path, entries: &mut Vec<PathBuf>) -> Result {
    use std::os::unix::fs::PermissionsExt as _;
    let meta = fs::symlink_metadata(path).map_err(at(path.display()))?;
    if meta.is_dir() {
        for entry in fs::read_dir(path).map_err(at(path.display()))? {
            let entry = entry.map_err(at(path.display()))?;
            normalize(&entry.path(), &relative.join(entry.file_name()), entries)?;
        }
        return Ok(());
    }
    if !meta.is_file() {
        return Err(format!("{} is neither a file nor a directory", path.display()));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o644)).map_err(at(path.display()))?;
    fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(SOURCE_DATE_EPOCH)))
        .map_err(at(path.display()))?;
    entries.push(relative.to_path_buf());
    Ok(())
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask sits in the workspace root").to_path_buf()
}

struct Workspace {
    target: PathBuf,
    version: String,
    repository: String,
    packages: Vec<Value>,
}

impl Workspace {
    fn load() -> Result<Self> {
        let text = capture(cargo().args(["metadata", "--format-version", "1", "--locked"]))?;
        let metadata: Value = serde_json::from_str(&text).map_err(|e| format!("cargo metadata: {e}"))?;
        let packages = metadata["packages"].as_array().cloned().ok_or("cargo metadata has no packages")?;
        let core = format!("{NAME}-core");
        let package =
            packages.iter().find(|p| p["name"] == core).ok_or_else(|| format!("cargo metadata has no {core}"))?;
        let field = |key: &str| package[key].as_str().map(str::to_owned).ok_or_else(|| format!("no {key} for {core}"));
        let target = metadata["target_directory"].as_str().ok_or("cargo metadata has no target_directory")?.into();
        Ok(Self { target, version: field("version")?, repository: field("repository")?, packages })
    }

    fn dist_dir(&self) -> PathBuf {
        root().join(format!("dist/v{}", self.version))
    }

    fn swift_archive_name(&self) -> String {
        format!("{NAME}-v{}-xcframework.zip", self.version)
    }

    fn staging(&self) -> Result<tempfile::TempDir> {
        tempfile::Builder::new().prefix("tokenmeter-").tempdir_in(&self.target).map_err(at(self.target.display()))
    }

    fn release_build(&self, targets: &[&str]) -> Result<Command> {
        let sysroot = capture(rustc().args(["--print", "sysroot"]))?;
        let verbose = capture(rustc().arg("-vV"))?;
        let commit = verbose
            .lines()
            .find_map(|line| line.strip_prefix("commit-hash: "))
            .ok_or("rustc -vV has no commit hash")?;
        let home = env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|home| home.join(".cargo")))
            .ok_or("neither CARGO_HOME nor a home directory is set")?;
        let mut flags = vec![
            format!("--remap-path-prefix={}=/tokenmeter", root().display()),
            format!("--remap-path-prefix={}=/cargo", home.display()),
            format!("--remap-path-prefix={sysroot}/lib/rustlib/src/rust=/rustc/{commit}"),
            format!("--remap-path-prefix={}=/target", self.target.display()),
        ];
        for package in self.packages.iter().filter(|p| !p["source"].is_null()) {
            let path = package["manifest_path"]
                .as_str()
                .and_then(|path| Path::new(path).parent())
                .ok_or("cargo metadata has no package directory")?;
            let name = package["name"].as_str().ok_or("cargo metadata has no package name")?;
            let version = package["version"].as_str().ok_or("cargo metadata has no package version")?;
            flags.push(format!("--remap-path-prefix={}=/cargo/{name}-{version}", path.display()));
        }
        let mut command = cargo();
        command
            .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
            .env("SOURCE_DATE_EPOCH", SOURCE_DATE_EPOCH.to_string())
            .args(["build", "-p", &format!("{NAME}-ffi"), "--release", "--locked"]);
        for target in targets {
            command.args(["--target", target]);
        }
        Ok(command)
    }
}

fn check_license(installed: &Path) -> Result {
    let copy = installed.join(LICENSE);
    let source = root().join(LICENSE);
    if fs::read(&source).map_err(at(source.display()))? != fs::read(&copy).map_err(at(copy.display()))? {
        return Err(format!("{} differs from {}", copy.display(), source.display()));
    }
    Ok(())
}

fn rustc() -> Command {
    let mut command = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    command.current_dir(root());
    command
}

fn cargo() -> Command {
    let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.current_dir(root());
    command
}

fn run(command: &mut Command) -> Result {
    eprintln!("+ {}", show(command));
    let status = command.status().map_err(at(show(command)))?;
    if status.success() { Ok(()) } else { Err(format!("{} failed: {status}", show(command))) }
}

fn capture(command: &mut Command) -> Result<String> {
    let output = command.stderr(Stdio::inherit()).output().map_err(at(show(command)))?;
    if !output.status.success() {
        return Err(format!("{} failed: {}", show(command), output.status));
    }
    String::from_utf8(output.stdout).map(|s| s.trim().to_owned()).map_err(at(show(command)))
}

fn show(command: &Command) -> String {
    let mut words = vec![command.get_program().to_string_lossy()];
    words.extend(command.get_args().map(|arg| arg.to_string_lossy()));
    words.join(" ")
}

fn fresh_dir(path: &Path) -> Result {
    if path.exists() {
        fs::remove_dir_all(path).map_err(at(path.display()))?;
    }
    fs::create_dir_all(path).map_err(at(path.display()))
}

fn copy(from: &Path, to: &Path) -> Result {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(at(parent.display()))?;
    }
    if from.is_dir() {
        fs::create_dir_all(to).map_err(at(to.display()))?;
        for entry in fs::read_dir(from).map_err(at(from.display()))? {
            let entry = entry.map_err(at(from.display()))?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to).map(drop).map_err(at(from.display()))
    }
}

fn write(path: &Path, text: &str) -> Result {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(at(parent.display()))?;
    }
    fs::write(path, text).map_err(at(path.display()))
}

fn at<E: Display>(what: impl Display) -> impl FnOnce(E) -> String {
    let what = what.to_string();
    move |error| format!("{what}: {error}")
}
