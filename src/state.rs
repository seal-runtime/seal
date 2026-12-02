use mluau::prelude::*;
use crate::prelude::*;
use crate::globals::{script, version};
use crate::std_io::output;
use crate::{require, std_err};

pub trait LuaStateExt {
    /// Creates a new state with seal's globals and JIT set up and sandbox (safeenv) enabled.
    /// Every Luau state seal creates should come from here.
    fn new_state(entry_path: Option<&str>) -> Self;
    fn load_from_chunk<'a>(&self, chunk: impl mluau::AsChunk + 'a, chunk_name: impl AsRef<str>) -> mluau::Chunk<'a>;
}

#[cfg_attr(target_os = "android", expect(unused_variables))]
fn set_jit(luau: &Lua) -> bool {
    let should_jit = match std::env::var("SEAL_NO_JIT") {
        Ok(var) if var.eq_ignore_ascii_case("true") => false,
        Ok(var) if var.eq_ignore_ascii_case("false") => true,
        Ok(_) => true,
        Err(_) => true,
    };

    #[cfg(not(target_os = "android"))]
    {
        luau.enable_jit(should_jit);
    }

    should_jit
}

/// this function must be called *before* sandbox is enabled and only directly from Lua::new_state.
/// Calling this function after sandbox is enabled may result in allowing user tampers to global env
/// to break seal's invariants and cause UB.
///
/// TODO: isolate each module from other modules so user code can't clobber seal's globals and thereby break seal internals
/// written in luau/luwu like formatter
fn set_globals(luau: &Lua, entry_path: Option<&str>) -> LuaEmptyResult {
    // everything loaded into this state is Luwu unless its chunk says otherwise (`seal eval`, `luau.eval`, ...)
    luau.set_compiler(mluau::Compiler::luwu());

    let globals: LuaTable = luau.globals();
    let luau_version: LuaString = globals.get("_VERSION")?;
    globals.raw_set("require", luau.create_wrapped_function(require::require)?)?;
    globals.raw_set("error", luau.create_function(std_err::error)?)?;
    globals.raw_set("p", luau.create_wrapped_function(output::simple_print_and_return)?)?;
    globals.raw_set("pp", luau.create_wrapped_function(output::pretty_print_and_return)?)?;
    globals.raw_set("dp", luau.create_wrapped_function(output::debug_print)?)?;
    globals.raw_set("print", luau.create_wrapped_function(output::pretty_print)?)?;
    globals.raw_set("ecall", luau.create_wrapped_function(std_err::ecall)?)?;
    globals.raw_set("warn", luau.create_wrapped_function(output::warn)?)?;
    globals.raw_set("_SEAL_VERSION", version::SEAL_VERSION)?;
    globals.raw_set("_VERSION", format!("seal {} (Luwu {})", version::display_version(), mluau::LUWU_COMMIT))?;
    globals.raw_set("_G", TableBuilder::create(luau)?.build()?)?;
    // TODO: move this to registry
    globals.raw_set("_REQUIRE_CACHE", TableBuilder::create(luau)?.build()?)?;
    globals.raw_set("script", script::create(luau, entry_path)?)?;

    let community_spec = version::create_community_spec(luau, &luau_version.to_string_lossy())?;
    globals.raw_set("_RUNTIME", community_spec.runtime)?;
    globals.raw_set("_LUAU", community_spec.luau)?;

    // this is correct and ensures seal's own globals are locked down.
    // enabling sandbox mode sets up user writeable globals proxy table
    globals.set_readonly(true);

    Ok(())
}

impl LuaStateExt for Lua {
    fn new_state(entry_path: Option<&str>) -> Self {
        let luau = Lua::default();
        set_jit(&luau);
        // globals are only set here directly after new state is created so user code cannot
        // touch new state yet
        if let Err(err) = set_globals(&luau, entry_path) {
            panic!("Unable to set up globals for Luwu state due to err: {}", err);
        }
        if let Err(err) = luau.sandbox(true) {
            panic!("Unable to enable sandbox on Luwu state due to err: {}", err);
        }
        // sandboxing froze all global tables but _G needs to be mutable.
        // _REQUIRE_CACHE also does but only by rust so we can just enable/disable it in rust when we need to in require
        let globals = luau.globals();
        #[allow(non_snake_case, reason = "that's what it's called")]
        let _G = globals.get::<LuaTable>("_G").expect("set_globals has added _G");
        _G.set_readonly(false);
        luau
    }

    fn load_from_chunk<'a>(&self, chunk: impl mluau::AsChunk + 'a, chunk_name: impl AsRef<str>) -> mluau::Chunk<'a> {
        let chunk_name = chunk_name.as_ref();
        let lang = mluau::Language::from_chunk_name(chunk_name).unwrap_or(mluau::Language::Luwu);
        #[allow(clippy::disallowed_methods, reason = "this is the only place we call luau.load directly")]
        self.load(chunk)
            .set_name(chunk_name)
            .set_language(lang)
    }
}
