#![deny(clippy::unwrap_used, reason = "
    seal prefers explicit panic! or unreachable!
    or even .expect in an expr context; all unwraps must be justified"
)]
// print/println! panics on io::ErrorKind::BrokenPipe
// which can cause seal to panic in normal operation (seal ./myscript | less)
#![warn(
    clippy::print_stdout, 
    reason="print!/println! can cause seal to panic in normal operation;
    - if you're in a function that returns LuaResult/LVR, use put! or puts! instead
    - otherwise you need to lock stdout and use writeln! and handle/ignore its Result:
        let stdout = std::io::stdout().lock();
        let _ = writeln!(stdout, <format string>, args);"
)]
#![warn(
    clippy::print_stderr,
    reason="eprint!/eprintln! may cause seal to panic in normal operation;
    - if you're in a function that returns LuaResult/LVR, use eput! or eputs! instead
    - otherwise you need to lock stderr and use writeln! and ignore/handle its Result:
        let stderr = std::io::stderr().lock();
        let _ = writeln!(stderr, <format string>, args);"
)]
// Path::join silently discards the receiver if the argument is absolute, which is a path
// traversal footgun whenever the joined segment comes from an archive entry, user input, etc.
// clippy's own join_absolute_paths only catches literal absolute-path arguments, not this
// runtime case, so we ban the method outright via clippy.toml's disallowed-methods.
#![warn(clippy::disallowed_methods, reason = "see clippy.toml for banned methods and why")]

// compiler doesn't mind and i dont want to have to go back and add & next time i end up using
// this value again and need to borrow
#![allow(clippy::needless_borrow)]

use crate::{prelude::*, setup::SetupOptions};
use mluau::prelude::*;

pub mod signatures;

use std::env;
use std::ffi::OsString;
use std::collections::VecDeque;
use std::fs;

pub mod prelude;
mod std_env;
mod std_fs;
mod std_json;
mod std_process;
mod std_time;
pub mod table_helpers;
#[macro_use]
mod err;
mod globals;
mod interop;
mod require;
mod std_crypt;
#[macro_use]
mod std_io;
mod std_terminal;
mod std_net;
mod std_serde;
mod std_str;
mod std_thread;
mod std_luau;
mod std_err;
mod sealconfig;
mod setup;
mod compile;
mod check;
mod std_args;
mod std_archive;
mod userdata;

use err::display_error_and_exit;
use sealconfig::SealConfig;
use globals::display_version;

type LuauLoadResult = LuaResult<Option<LuauLoadInfo>>;
struct LuauLoadInfo {
    luau: Lua,
    code: Chunk<'static>,
    /// chunk_name is basically the entry_path except it's always an absolute path
    chunk_name: String,
}

type Args = VecDeque<OsString>;
#[derive(Debug)]
enum SealCommand {
    /**
    Runs `seal` with a valid luau module path/filename (must be `*.luau`/`*.luwu` or directory w/ `init.luau`/`init.luwu`)

    ## Examples:
    * `seal ./hi.luau`
    * `seal ./hi.luau meow1 meow2`
    */
    Default { filename: String },
    /**
    Evaluate some string `src` with `seal`; `fs`, `http`, and `process` libs are already loaded in for convenience.

    ## Examples:
    * `seal eval 'print("hi")'`
    * `seal eval 'print(process.shell({ program = "seal -h" }):unwrap())'`
    * `echo 'print("hi")' | seal eval -` (reads src from stdin until EOF)
    */
    Eval(Args),
    /**
    Run `seal` at the project (at your cwd)'s entrypoint, usually `./src/main.luau` unless configured otherwise.

    ## Examples:
    * `seal run arg1 arg2`
    */
    Run,
    /// `seal setup` | `seal project` | `seal script` | `seal setup custom <args>`
    Setup(SetupOptions),
    Regen,
    /// Display `seal` help.
    DefaultHelp,
    CommandHelp(Box<SealCommand>),
    HelpCommandHelp,
    SealConfigHelp,
    /// `seal test` (runs test_path from config.luau)
    Test,
    Version,
    /// not yet implemented
    Repl,
    ExecStandalone(Vec<u8>),
    /// Compiles project codebase to standalone executable (or bundles to a .luau file)
    /// seal compile ./myfile.luau sets ./myfile.luau as the entry point file (otherwise defaults to .seal/config.luau entry_path)
    /// seal compile [path.luau] -o binname names the output executable 'binname'
    /// seal compile [path.luau] -o filename.luau bundles the project's sourcecode into filename.luau without making a standalone executable
    Compile(Args),
    Bundle(Args),
    /// Type checks and lints Luau and Luwu files: `seal check .`, `seal check ./src/main.luau`, `seal check --defs ./zune.d.luau .`
    Check(Args),
}

impl SealCommand {
    fn from(s: &str, args: Args) -> LuaResult<Self> {
        Ok(match s {
            "version" | "--version" | "-V" => Self::Version,
            "regen" => Self::Regen,
            "setup" | "s" => Self::Setup(SetupOptions::from_args(&args)?),
            "project" | "sp" => Self::Setup(SetupOptions::Project),
            "script" | "ss" => Self::Setup(SetupOptions::Script),
            "custom" | "sc" => Self::Setup(SetupOptions::Custom),
            "compile" => Self::Compile(args),
            "bundle" => Self::Bundle(args),
            "check" | "c" => Self::Check(args),
            "eval" | "e" => Self::Eval(args.clone()),
            "run" | "r" => Self::Run,
            "test" | "t" => Self::Test,
            "repl" | "i" => Self::Repl,
            "help" | "h" => Self::figure_out_which_command_we_need_help_with(args)?,
            // default case `seal ./myfile.luau`
            filename => Self::Default { filename: filename.to_owned() },
        })
    }
    // rest of the SealCommand impl defined at the bottom of main.rs
}

fn set_fflags<const N: usize>(flags: [&'static str; N]) -> LuaResult<()> {
    for flag in flags {
        if mluau::Lua::set_fflag(flag, true).is_err() {
            eputs!("[WARN] unable to enable Luau FFlag '{}'; was Luau updated and the flag removed?", flag)?;
        }
    }
    Ok(())
}


fn main() -> LuaResult<()> {
    // We intercept SIGABRT on *nix to prevent core dumps when seal is used as a child process
    err::setup_sigabrt_handler();
    err::setup_panic_hook(); // seal panic = seal bug; we shouldn't panic in normal operation

    let args: VecDeque<OsString> = env::args_os().collect();
    
    if let Err(err) = std_env::vars::initialize_dotenv() {
        display_error_and_exit(err);
    }

    crate::std_io::input::EXPECT_OUTPUT_STREAMS.initialize_and_check();

    set_fflags([
        "LuauExportValueSyntax",
        "LuwuDefaultArguments",
        "LuwuGenericNominals",
        "LuwuExportedClassIsNilWorkaround",
        "LuwuTableDiscard",
        "LuwuNoinlineAttribute",
        "LuwuDestructuring",
        "LuwuDeclareStatements",
        "DebugLuwuCompilerTrustsTypeAnnotations",
        "LuwuTraits",
        "DebugLuwuUserDefinedRefinements",
        "LuwuIfLocal",
        "LuwuDoExpr",
        "LuwuTableComprehensions",
        "LuwuTableFunctionFields",
        "LuwuOctalLiterals",
        "DebugLuwuPoperators",
        "DebugLuwuMatchExpressions",
        "LuwuAttributesEverywhere",
        "LuwuBufferIsFrozen",
        "DebugLuwuBufferBatched",
        "DebugLuwuBufferComparison",
        "LuwuExternTypeGenericMethods",
        "LuwuStringExtensions",
        "LuwuStringFormatFastcall",
        "DebugLuwuEncourageInline",
        "DebugLuwuBuiltinClasses",
        "DebugLuwuTryExpressions",
        "DebugLuwuOkOperators",
        "DebugLuwuIntegers",
        "DebugLuwuBundles"
    ])?;

    let command = match SealCommand::parse(args) {
        Ok(command) => command,
        Err(err) => display_error_and_exit(err),
    };

    let info_result = match command {
        SealCommand::Default { filename } => {
            resolve_file(filename, "seal")
        },
        SealCommand::Eval(args) => seal_eval(args),
        SealCommand::Run => seal_run(),
        SealCommand::Setup(options) => seal_setup(options),
        SealCommand::Regen => seal_regen(),
        SealCommand::Test => seal_test(),
        SealCommand::Version => {
            puts!("{}", display_version())?;
            Ok(None)
        },
        SealCommand::CommandHelp(command) => command.help(),
        help @ SealCommand::DefaultHelp |
        help @ SealCommand::HelpCommandHelp |
        help @ SealCommand::SealConfigHelp => help.help(),
        SealCommand::Repl => {
            wrap_err!("seal repl coming SOON (tm)")
        },
        SealCommand::Compile(args) => compile::run(args, false),
        SealCommand::Bundle(args) => compile::run(args, true),
        SealCommand::Check(args) => check::run(args),
        SealCommand::ExecStandalone(bytecode) => seal_standalone(bytecode),
    };

    let LuauLoadInfo { luau, code, chunk_name } = match info_result {
        Ok(Some(info)) => info,
        Ok(None) => return Ok(()),
        Err(err) => display_error_and_exit(err),
    };

    let func = match luau.load_from_chunk(code, &chunk_name).into_function() {
        Ok(func) => func,
        Err(err) => display_error_and_exit(err),
    };

    match func.call_with_err::<(), WrappedError>(()) {
        Ok(()) => Ok(()),
        Err(err) => err::display_raised_error_and_exit(&luau, err),
    }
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

fn resolve_file(requested_path: String, function_name: &'static str) -> LuauLoadResult {
    if requested_path.ends_with(".lua") {
        return wrap_err!("{}: wrong language! seal only runs .luau and .luwu files", function_name);
    }
    let Some(chunk_name) = require::get_chunk_name_for_module(&requested_path, function_name)? else {
        return wrap_err!("'{}' not found; does it exist and is it either a .luau/.luwu file or directory with an init.luau/init.luwu?", requested_path);
    };

    let luau = Lua::default();
    if let Err(err) = luau.sandbox(true) {
        return wrap_err!("{}: unable to enable Luau safeenv (sandbox mode) on chunk '{}' due to err: {}", function_name, chunk_name, err);
    };

    set_jit(&luau);

    globals::set_globals(&luau, chunk_name.clone())?;

    let mut src = match fs::read_to_string(&chunk_name) {
        Ok(src) => src,
        Err(err) => {
            return wrap_err!("{}: unable to read file at '{}' due to err: {}", function_name, chunk_name, err);
        }
    };

    // handle shebangs by stripping first line from \n
    if src.starts_with("#!") && let Some(first_newline_pos) = src.find('\n') {
        src = src[first_newline_pos + 1..].to_string();
    }

    Ok(Some(LuauLoadInfo { luau, code: Chunk::src(src), chunk_name }))
}

fn seal_eval(mut args: Args) -> LuauLoadResult {
    let Some(os_src) = args.pop_front() else {
        return wrap_err!("seal eval got nothing to eval, did you forget to pass me the src? ('seal eval -' to read from stdin)");
    };
    let src = if os_src == "-" {
        let (bytes, _eof) = match std_io::input::read_from_stdin(None, None) {
            Ok(result) => result,
            Err(err) => {
                return wrap_err!("seal eval -: unable to read src from stdin: {}", err);
            }
        };
        match String::from_utf8(bytes) {
            Ok(src) => src,
            Err(_) => {
                return wrap_err!("seal eval -: luau code read from stdin must be valid utf-8");
            }
        }
    } else {
        let Ok(src) = os_src.into_string() else {
            return wrap_err!("seal eval: luau code must be valid utf-8");
        };
        src
    };

    let luau = Lua::default();
    let globals = luau.globals();
    // try to give chunk a debug name so cwd relative requires work
    let cwd = match std::env::current_dir() {
        Ok(mut cwd) => {
            cwd.push("eval!.luwu");
            cwd
        },
        Err(_) => {
            std::path::PathBuf::from("eval!.luwu")
        }
    };

    globals::set_globals(&luau, cwd.to_str().unwrap_or("eval!.luwu"))?;

    // eval comes with a few libs builtin
    globals.raw_set("fs", ok_table(std_fs::create(&luau))?)?;
    globals.raw_set("process", ok_table(std_process::create(&luau))?)?;
    globals.raw_set("http", ok_table(std_net::http::create(&luau))?)?;
    globals.raw_set("tar", ok_table(std_archive::libraries::Tar::create(&luau))?)?;
    globals.raw_set("zip", ok_table(std_archive::libraries::Zip::create(&luau))?)?;
    globals.raw_set("json", ok_table(std_json::create(&luau))?)?;

    Ok(Some(LuauLoadInfo {
        luau,
        code: Chunk::src(src),
        // relative require probs wont work atm
        chunk_name: std_env::get_cwd("seal eval")?
            .to_string_lossy()
            .into_owned(),
    }))
}

/// seal run basically just tries to run the entrypoint of the codebase if present
/// defaulting to ./src/main.luau and optionally specified/overriden in a .seal/config.luau
fn seal_run() -> LuauLoadResult {
    let function_name = "seal run";
    let luau = Lua::default();
    let entry_path = match SealConfig::read(&luau, None, function_name)? {
        Some(config) => config.entry_path,
        None => {
            return wrap_err!("{}: project missing .seal/config.luau and src/main.luau (default entry_path); \
            use seal ./filename.luau to run a specific file", function_name);
        },
    };
    globals::set_globals(&luau, entry_path.clone())?;
    resolve_file(entry_path, function_name)
}

fn seal_test() -> LuauLoadResult {
    let function_name = "seal test";
    let luau = Lua::default();
    let test_path = match SealConfig::read(&luau, None, function_name)? {
        Some(config) => config.test_path,
        None => {
            return wrap_err!("{}: no .seal/config.luau located upwards of your cwd; \
            use seal ./filename.luau to run a specific file", function_name);
        },
    };
    if let Some(test_path) = test_path {
        globals::set_globals(&luau, test_path.clone())?;
        resolve_file(test_path, function_name)
    } else {
        wrap_err!("{}: attempt to test a project without a 'test_path' field set in .seal/config.luau", function_name)
    }
}

fn seal_setup(options: SetupOptions) -> LuauLoadResult {
    setup::run(options)?;
    Ok(None)
}

fn seal_regen() -> LuauLoadResult {
    setup::regen()?;
    Ok(None)
}

fn seal_standalone(bytecode: Vec<u8>) -> LuauLoadResult {
    let luau = Lua::new();
    let entry_path = std::env::current_exe().unwrap_or_default();
    let entry_path = entry_path.to_string_lossy().into_owned();

    set_jit(&luau);

    globals::set_globals(&luau, &entry_path)?;

    // SAFETY: standalone bytecode should be valid bytecode for this version of Luau
    // unless a user has mutated the bytecode in place in the standaone executable file,
    // in which case the user asserts responsibility for providing valid bytecode.
    let bytecode = unsafe { Chunk::bytecode(bytecode) };

    Ok(Some(LuauLoadInfo {
        luau,
        code: bytecode,
        chunk_name: entry_path
    }))
}

const HELP_SRC: &str = include_str!("./scripts/seal_help.luau");

impl SealCommand {
    fn parse(mut args: Args) -> LuaResult<SealCommand> {
        if let Some(bytecode) = compile::extract_bytecode(None) {
            return Ok(Self::ExecStandalone(bytecode))
        }

        // discard first arg (always "seal")
        let _ = args.pop_front();

        // show help if user runs seal w/out anything else
        let Some(first_arg) = args.pop_front() else {
            eputs!("seal: you didn't pass me anything :(\n  (expected file to run or command, displaying help)")?;
            return Ok(Self::DefaultHelp);
        };

        // command/filename should be utf-8
        let Some(first_arg) = first_arg.to_str() else {
            return wrap_err!("seal: filename/command not valid utf-8");
        };

        if first_arg == "--help" || first_arg == "-h" {
            return Ok(Self::DefaultHelp)
        }

        let command = Self::from(first_arg, args.clone())?;
        // `seal ./mycli.luau --help` should be passed to ./mycli.luau not directly to seal
        // same with `seal run --help` where --help should be passed to entry point
        if command.next_is_help(&args) && !command.skip_help() {
            Ok(Self::CommandHelp(Box::new(command)))
        } else {
            Ok(command)
        }
    }
    fn skip_help(&self) -> bool {
        matches!(self, Self::Default { .. }) || matches!(self, Self::Run)
    }
    fn help(&self) -> LuauLoadResult {
        let luau_to_run_help = Lua::default();
        let name = "seal/scripts/seal_help.luau";
        globals::set_globals(&luau_to_run_help, name)?;
        let help_table = match luau_to_run_help.load_from_chunk(HELP_SRC, name).eval() {
            Ok(LuaValue::Table(t)) => t,
            Ok(other) => {
                panic!("what did seal help return other than the help table?? (got {:?})", other);
            },
            Err(err) => {
                panic!("seal help errored at runtime: {}", err);
            }
        };
        let help_function: LuaFunction = help_table.raw_get::<LuaFunction>(match self {
            Self::Default {..} | Self::DefaultHelp => "default",
            Self::Eval(_) => "eval",
            Self::Run => "run",
            Self::Setup(_) => "setup",
            Self::Regen => "regen",
            Self::Test => "test",
            Self::HelpCommandHelp => "help",
            Self::SealConfigHelp => "config",
            Self::Compile(_) => "compile",
            Self::Bundle(_) => "bundle",
            Self::Check(_) => "check",
            other => {
                return wrap_err!("help not yet implemented for command {:#?}", other);
            },
        })?;
        puts!("{}", help_function.call_wrapped::<String>(LuaNil)?)?;
        Ok(None)
    }
    fn next_is_help(&self, args: &Args) -> bool {
        if let Some(next) = args.front() && let Some(arg) = next.to_str() {
            matches!(arg, "-h" | "--help")
        } else {
            false
        }
    }
    fn figure_out_which_command_we_need_help_with(mut args: Args) -> LuaResult<SealCommand> {
        Ok(if let Some(arg) = args.pop_front() && let Ok(arg) = arg.into_string() {
            if arg == "config" {
                Self::SealConfigHelp
            } else if arg == "help" || arg == "h" {
                // `seal help help` or `seal help h`
                Self::HelpCommandHelp
            } else {
                Self::CommandHelp(Box::new(Self::from(&arg, args)?))
            }
        } else {
            Self::DefaultHelp
        })
    }
}
