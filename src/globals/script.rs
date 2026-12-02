use std::path::{Path, PathBuf};

use mluau::prelude::*;
use crate::prelude::*;

pub fn create(luau: &Lua, entry_path: Option<&str>) -> LuaResult<LuaTable> {
    TableBuilder::create(luau)?
        .with_value("entry_path", entry_path.unwrap_or("not specified"))?
        .with_function_and_signature("path", get_script_path, c"script:path() -> string")?
        .with_function_and_signature("parent", get_script_parent, c"script:parent() -> string")?
        .with_function_and_signature("project", get_script_project, c"script:project(n: number?) -> string")?
        .build_readonly()
}

const SCRIPT_PATH_SRC: &str = r#"
    local requiring_file = ""
    local debug_name: string = (debug :: any).info(3, "s") --[[ this should give us the
        debug name (set by luau.load().set_name) for the chunk that called require(),
        in the format `[string "./src/somewhere.luau"]`
    ]]
    requiring_file = string.sub(debug_name, 10, -3) -- grabs the part between `[string "` and `"]`
    return requiring_file
"#;

pub fn get_debug_name(luau: &Lua) -> LuaResult<String> {
    let chunk = Chunk::src(SCRIPT_PATH_SRC);
    luau.load_from_chunk(chunk, "get requiring file").eval_wrapped()
}

pub fn get_script_path(luau: &Lua, _multivalue: LuaMultiValue) -> LuaValueResult {
    let requiring_file = get_debug_name(luau)?;
    let requiring_file = luau.create_string(&requiring_file)?;
    Ok(LuaValue::String(requiring_file))
}

pub fn get_script_parent(luau: &Lua, _multivalue: LuaMultiValue) -> LuaValueResult {
    let requiring_parent = {
        let chunk = Chunk::src(SCRIPT_PATH_SRC);
        let result: LuaString = luau.load_from_chunk(chunk, "get requiring file").eval()?;
        let script_path = result.to_string_lossy();
        match std::path::PathBuf::from(script_path).parent() {
            Some(parent) => parent.to_string_lossy().to_string(),
            None => {
                return wrap_err!("script:parent(): script does not have a parent :skull 💀:");
            }
        }
    };
    let parent_string = luau.create_string(&requiring_parent)?;
    Ok(LuaValue::String(parent_string))
}

pub fn find_project(path: &str, projects_up: usize) -> Option<PathBuf> {
    let mut current = Path::new(path).to_path_buf();

    if current.is_file() {
        current = current.parent()?.to_path_buf();
    }

    let mut matches = 0;

    loop {
        #[allow(clippy::disallowed_methods, reason = "joining with a RHS literal is safe")]
        let seal_dir = current.join(".seal");
        if seal_dir.is_dir() {
            matches += 1;
            if matches == projects_up {
                return Some(current);
            }
        }

        // Move up one directory
        match current.parent() {
            Some(parent) => current = parent.to_path_buf(),
            None => break, // Reached filesystem root
        }
    }

    None
}

pub fn get_script_project(luau: &Lua, mut multivalue: LuaMultiValue) -> LuaValueResult {
    let function_name = "script:project(n: number?)";
    pop_self(&mut multivalue, function_name)?;
    let projects_up = match multivalue.pop_front() {
        Some(LuaValue::Integer(i)) => int_to_usize(i, function_name, "n")?,
        Some(LuaValue::Number(f)) => float_to_usize(f, function_name, "n")?,
        Some(LuaNil) | None => 1,
        Some(other) => {
            return wrap_err!("{} expected number of projects up to be a number or nil/unspecified, got: {:?}", function_name, other);
        }
    };

    let requiring_file = get_debug_name(luau)?;
    match find_project(&requiring_file, projects_up) {
        Some(project) => ok_string(project.to_string_lossy().to_string(), luau),
        None => {
            wrap_err!("{}: project not found relative to '{}'! consider using fs.path.project instead (which doesn't error)", function_name, requiring_file)
        }
    }
}
