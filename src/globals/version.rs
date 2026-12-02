use mluau::prelude::*;
use crate::prelude::*;

pub const SEAL_VERSION: &str = env!("CARGO_PKG_VERSION");
const GIT_COMMIT: &str = env!("GIT_COMMIT_HASH");
const GIT_COMMIT_SHORT: &str = env!("GIT_COMMIT_SHORT");
const GIT_BRANCH: &str = env!("GIT_BRANCH");
const SEAL_URL: &str = "https://github.com/seal-runtime/seal";
const LUWU_URL: &str = "https://github.com/luwu-community/luwu";

/// The version for `seal --version`, `_VERSION` and `_RUNTIME`;
/// if this is a prerelease, adds the commit seal was built from as semver build metadata (`0.9.0-rc.1+46720d4`)
pub fn display_version() -> String {
    if SEAL_VERSION.contains('-') {
        format!("{}+{}", SEAL_VERSION, GIT_COMMIT_SHORT)
    } else {
        SEAL_VERSION.to_string()
    }
}

fn parse_semver(version: &str) -> (u64, u64, u64, Option<String>, Option<String>) {
    let (version_core, build) = match version.find('+') {
        Some(i) => (&version[..i], Some(version[i + 1..].to_string())),
        None => (version, None),
    };
    let (version_numbers, prerelease) = match version_core.find('-') {
        Some(i) => (&version_core[..i], Some(version_core[i + 1..].to_string())),
        None => (version_core, None),
    };
    let parts: Vec<&str> = version_numbers.split('.').collect();
    let major = parts.first().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch, prerelease, build)
}

pub struct CommunitySpec {
    pub runtime: LuaTable,
    pub luau: LuaTable,
}

pub fn create_community_spec(luau: &Lua, raw_luau_version: &str) -> LuaResult<CommunitySpec> {
    Ok(CommunitySpec {
        runtime: runtime_spec(luau)?,
        luau: luau_spec(luau, raw_luau_version)?,
    })
}

/// Create _RUNTIME global according to the spec at https://gist.github.com/Bottersnike/001470cbbb0cd63d9790a542ed5be1bf
fn runtime_spec(luau: &Lua) -> LuaResult<LuaTable> {
    let display = display_version();
    let (major, minor, patch, prerelease, build) = parse_semver(&display);

    let semantic = TableBuilder::create(luau)?
        .with_value("major", major)?
        .with_value("minor", minor)?
        .with_value("patch", patch)?
        .with_value("prerelease", prerelease)?
        .with_value("build", build)?
        .build_readonly()?;

    let git = TableBuilder::create(luau)?
        .with_value("url", SEAL_URL)?
        .with_value("commit", GIT_COMMIT)?
        .with_value("branch", GIT_BRANCH)?
        .build_readonly()?;

    let version = TableBuilder::create(luau)?
        .with_value("display", display)?
        .with_value("semantic", semantic)?
        .with_value("git", git)?
        .build_readonly()?;

    let extra = TableBuilder::create(luau)?
        .with_value("jit", cfg!(not(target_os = "android")))?
        .with_value("debug", cfg!(debug_assertions))?
        .build_readonly()?;

    TableBuilder::create(luau)?
        .with_value("name", "seal")?
        .with_value("version", version)?
        .with_value("url", SEAL_URL)?
        .with_value("extra", extra)?
        .build_readonly()
}

/// Create _LUAU global according to the spec at https://gist.github.com/Bottersnike/001470cbbb0cd63d9790a542ed5be1bf
fn luau_spec(luau: &Lua, raw_luau_version: &str) -> LuaResult<LuaTable> {
    // raw_luau_version is "Luau 0.722" — strip "Luau " prefix
    let display = raw_luau_version.strip_prefix("Luau ").unwrap_or(raw_luau_version);
    let mut parts = display.splitn(2, '.');
    let major: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);

    let version = TableBuilder::create(luau)?
        .with_value("display", display)?
        .with_value("major", major)?
        .with_value("minor", minor)?
        .build_readonly()?;

    TableBuilder::create(luau)?
        .with_value("version", version)?
        .with_value("url", LUWU_URL)?
        .build_readonly()
}
