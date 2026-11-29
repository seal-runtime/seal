use mluau::{FunctionMutExt, prelude::*};
pub use mluau::ChunkSource as Chunk;

/// luau's actual limit: array/hash parts of a table can each hold at most `1 << MAXBITS` entries,
/// where MAXBITS is 26 (see luau/VM/src/ltable.cpp); exceeding this aborts the process, so this
/// constant must never be looser than luau's real MAXSIZE
pub const MAX_TABLE_SIZE: usize = 1 << 26;

pub use crate::{
    userdata::WrappedFunction,  // TODO: Consider removing it
    userdata::Wrapped,
    userdata::WrappedUserData,
    userdata::WrappedUserDataExt,
    userdata::WrappedUserDataFields,
    userdata::WrappedUserDataMethods,
    userdata::CallWrapped,
    userdata::CallWrappedChunk
};

pub use crate::{
    std_io::colors, wrap_err, table_helpers::TableBuilder,
    put, puts, eput, eputs, signatures, std_err::WrappedError
};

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

impl LuaStateExt for Lua {
    fn new_state(entry_path: Option<&str>) -> Self {
        let luau = Lua::default();
        set_jit(&luau);
        // SAFETY: globals are only set here directly after new state is created so user code cannot
        // touch new state yet
        if let Err(err) = unsafe { crate::globals::set_globals(&luau, entry_path) } {
            panic!("Unable to set up globals for Luwu state due to err: {}", err);
        }
        if let Err(err) = luau.sandbox(true) {
            panic!("Unable to enable sandbox on Luwu state due to err: {}", err);
        }
        // sandboxing froze all global tables but _G needs to be mutable.
        // _REQUIRE_CACHE also does but only by rust so we can just enable/disable it in rust when we need to in require
        let globals = luau.globals();
        #[allow(non_snake_case, reason = "that's what it's called")]
        let _G = globals.get::<LuaTable>("_G").expect("globals::set_globals has added _G");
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

pub type LuaValueResult = LuaResult<LuaValue>;
/// This is a new replacement for LVR; main difference is these returns values
/// without converting them into luarefs...improves performance considerably
/// like by 40-60 ns...
pub type WrappedResult<T> = LuaResult<Wrapped<T>>;
pub type LuaEmptyResult = LuaResult<()>;
pub type LuaMultiResult = LuaResult<LuaMultiValue>;

// wraps returns of stdlib::create functions with Ok(LuaValue::Table(t))
pub fn ok_table(t: LuaResult<LuaTable>) -> LuaValueResult {
    Ok(LuaValue::Table(t?))
}

pub fn ok_function(f: fn(&Lua, LuaValue) -> LuaValueResult, luau: &Lua) -> LuaValueResult {
    Ok(LuaValue::Function(luau.create_wrapped_function(f)?))
}

// TODO: figure out how to get generics working for ok_function so we don't need multiple functions to do this
pub fn ok_function_multi_returns_value(f: fn(&Lua, LuaMultiValue) -> LuaValueResult, luau: &Lua) -> LuaValueResult {
    Ok(LuaValue::Function(luau.create_wrapped_function(f)?))
}

pub fn ok_function_multi_returns_multi(f: fn(&Lua, LuaMultiValue) -> LuaMultiResult, luau: &Lua) -> LuaValueResult {
    Ok(LuaValue::Function(luau.create_wrapped_function(f)?))
}

pub fn ok_function_mut<F, I, Fn>(f: Fn, luau: &Lua) -> LuaValueResult
where
    F: FromLuaMulti + 'static,
    I: IntoLuaMulti + 'static,
    Fn: FnMut(&Lua, F) -> LuaResult<I> + 'static,
{
    Ok(LuaValue::Function(luau.create_function_mut(f)?))
}

pub fn ok_string<S: AsRef<[u8]>>(s: S, luau: &Lua) -> LuaValueResult {
    Ok(LuaValue::String(luau.create_string(s)?))
}

pub fn ok_buffy(b: Vec<u8>, luau: &Lua) -> LuaValueResult {
    let b = luau.create_external_buffer_mut(b)?;
    Ok(LuaValue::Buffer(b))
}

pub fn ok_userdata<S: WrappedUserData + 'static>(u: S, luau: &Lua) -> LuaValueResult {
    Ok(LuaValue::UserData(luau.create_wrapped_userdata(u)?))
}

pub fn pop_self(multivalue: &mut LuaMultiValue, function_name: &'static str) -> LuaEmptyResult {
    match multivalue.pop_front() {
        Some(LuaValue::Table(_s)) => Ok(()),
        Some(other) => {
            wrap_err!("{} expected to be called with self, got: {:?}; did you forget to use methodcall syntax (:)?", function_name, other)
        },
        None => {
            wrap_err!("{} incorrectly called with zero arguments, expected self", function_name)
        }
    }
}

pub fn deprecate<S: std::fmt::Display>(api: S, use_instead: S, luau: &Lua) -> LuaEmptyResult {
    let r = std::env::var("SEAL_ALLOW_DEPRECATED");
    if let Ok(allow) = r && allow.eq_ignore_ascii_case("true") {
        Ok(())
    } else {
        let info = DebugInfo::from_caller(luau, "deprecate")?;
        eputs!("{}[DEPRECATED]{} {} will be removed, use {} instead ({}:{})", colors::BOLD_YELLOW, colors::RESET, api, use_instead, info.source, info.line)?;
        Ok(())
    }
}
pub struct DebugInfo {
    pub source: String,
    pub line: String,
    pub function_name: String,
}
impl DebugInfo {
    /// returns location info from the luau function that called the current (presumably rust) function
    pub fn from_caller(luau: &Lua, function_name: &'static str) -> LuaResult<Self> {
        const SLN_SRC: &str = r#"
            local source, line, function_name = debug.info(3, "sln")
            return {
                source = source,
                line = line,
                function_name = if function_name == "" then "top level" else function_name,
            }
        "#;
        let chunk = Chunk::src(SLN_SRC);
        let LuaValue::Table(info) = luau.load_from_chunk(chunk, "getting da debug info").eval()? else {
            return wrap_err!("{}: can't get debug info", function_name);
        };
        let source = match info.raw_get("source")? {
            LuaValue::String(s) => s.to_string_lossy(),
            LuaNil => String::from("<SOURCE NOT FOUND>"),
            other => {
                return wrap_err!("{}: expected source to be a string, got: {:?}", function_name, other);
            }
        };
        let line = match info.raw_get("line")? {
            LuaValue::Integer(n) => n.to_string(),
            LuaNil => String::from("<LINE NOT FOUND>"),
            other => {
                return wrap_err!("{}: expected line, got: {:?}", function_name, other);
            }
        };
        let caller_function_name = match info.raw_get("function_name")? {
            LuaValue::String(s) => s.to_string_lossy(),
            LuaNil => String::from("<FUNCTION NAME NOT FOUND>"),
            other => {
                return wrap_err!("{}: expected function_name to be a string, got: {:?}", function_name, other);
            }
        };

        Ok(Self { source, line, function_name: caller_function_name })
    }
}


/// widens a `LuaInteger` to `i64`. `LuaInteger` is `i32` on 32-bit targets (e.g. armv7 android) and
/// `i64` everywhere else; use this instead of `as i64` so the conversion doesn't trigger
/// clippy::unnecessary_cast on 64-bit platforms where `LuaInteger` is already `i64`
pub fn int_to_i64(i: LuaInteger) -> i64 {
    #[allow(clippy::useless_conversion, reason = "needed on platforms where LuaInteger is i32")]
    i64::from(i)
}

/// safely convert i64 to usize while handling common problems like negatives and out of ranges
pub fn int_to_usize(i: LuaInteger, function_name: &str, parameter_name: &'static str) -> LuaResult<usize> {
    if i.is_negative() {
        return wrap_err!("{}: {} represents a byte offset or countable number and cannot be negative (got {})", function_name, parameter_name, i);
    }
    match usize::try_from(i) {
        Ok(u) => Ok(u),
        Err(err) => {
            wrap_err!("{}: {} can't safely be converted from i64 to usize because {}", function_name, parameter_name, err)
        }
    }
}

pub fn int_to_u64(i: LuaInteger, function_name: &'static str, parameter_name: &'static str) -> LuaResult<u64> {
    if i.is_negative() {
        return wrap_err!("{}: {} must be positive (got: {})", function_name, parameter_name, i);
    }
    match u64::try_from(i) {
        Ok(u) => Ok(u),
        Err(err) => {
            wrap_err!("{}: {} can't safely be converted from i64 to u64 because {}", function_name, parameter_name, err)
        }
    }
}

/// safely convert float param to usize, giving a good error reason if it didn't successfully convert
pub fn float_to_usize(f: f64, function_name: &'static str, parameter_name: &'static str) -> LuaResult<usize> {
    let truncated = f.trunc();
    if truncated.is_nan() || truncated.is_infinite() {
        wrap_err!("{}: {} cannot be NaN nor infinite", function_name, parameter_name)
    } else if truncated.is_sign_negative() {
        wrap_err!("{}: {} represents a byte offset and cannot be negative (got: {})", function_name, parameter_name, truncated)
    } else if truncated > usize::MAX as f64 {
        wrap_err!("{}: expected {} to be convertible into usize, however provided float is too big to fit (got: {})", function_name, parameter_name, f)
    } else if truncated == f {
        // SAFETY: we just checked nan/infinite/size/negative right above
        let i = unsafe { truncated.to_int_unchecked() };
        int_to_usize(i, function_name, parameter_name)
    } else {
        wrap_err!("{} expected {} to be an integer number, unexpectedly got a float: {}", function_name, parameter_name, f)
    }
}

pub fn int_to_u32(i: LuaInteger, function_name: &'static str, parameter_name: &'static str) -> LuaResult<u32> {
    if i.is_negative() {
        return wrap_err!("{}: {} must be positive (got: {})", function_name, parameter_name, i);
    }
    match u32::try_from(i) {
        Ok(u) => Ok(u),
        Err(err) => {
            wrap_err!("{}: {} can't safely be converted from i64 to u32 because {}", function_name, parameter_name, err)
        }
    }
}

/// safely convert float param to u32, giving a good error reason if conversion wasn't successful
pub fn float_to_u32(f: f64, function_name: &'static str, parameter_name: &'static str) -> LuaResult<u32> {
    let truncated = f.trunc();
    if truncated.is_nan() || truncated.is_infinite() {
        wrap_err!("{}: {} cannot be NaN nor infinite", function_name, parameter_name)
    } else if truncated.is_sign_negative() {
        wrap_err!("{}: {} cannot be negative (got: {})", function_name, parameter_name, f)
    } else if truncated > u32::MAX as f64 {
        wrap_err!("{} expected {} to be convertible to u32, but provided float is too big to fit (got: {})", function_name, parameter_name, f)
    } else if truncated == f {
        // SAFETY: just checked nan/infinite/size/negative right above
        let u: u32 = unsafe { truncated.to_int_unchecked() };
        Ok(u)
    } else {
        wrap_err!("{} expected {} to be an integer, unexpectedly got a float: {}", function_name, parameter_name, f)
    }
}

pub fn float_to_u16(f: f64, function_name: &'static str, parameter_name: &'static str) -> LuaResult<u16> {
    if f.trunc() != f {
        return wrap_err!("{}: {} should be a positive whole number, got a number with a decimal point/fractional point component: {}", function_name, parameter_name, f);
    } else if f.is_nan() || f.is_infinite() {
        return wrap_err!("{}: {} cannot be NaN nor infinite", function_name, parameter_name);
    } else if f.is_sign_negative() {
        return wrap_err!("{}: {} should be a positive whole number, but its sign is not positive (got: {})", function_name, parameter_name, f);
    } else if f > u16::MAX as f64 {
        return wrap_err!("{}: {} value {} is too large to fit in a u16", function_name, parameter_name, f);
    }

    // SAFETY: we just checked nan/infinite/bounds/negative right above.
    let u: u16 = unsafe { f.to_int_unchecked() };
    Ok(u)
}

pub fn int_to_u16(i: LuaInteger, function_name: &'static str, parameter_name: &'static str) -> LuaResult<u16> {
    if i.is_negative() {
        return wrap_err!("{}: {} must be positive (got: {})", function_name, parameter_name, i);
    }
    match u16::try_from(i) {
        Ok(u) => Ok(u),
        Err(err) => {
            wrap_err!("{}: {} can't safely be converted from i64 to u16 because {}", function_name, parameter_name, err)
        }
    }
}

pub fn int_to_i32(i: LuaInteger, function_name: &'static str, parameter_name: &'static str) -> LuaResult<i32> {
    match i32::try_from(i) {
        Ok(i) => Ok(i),
        Err(err) => {
            wrap_err!("{}: {} can't safely be converted from i64 to i32 because {}", function_name, parameter_name, err)
        }
    }
}

/// safely convert float param to i32, giving a good error reason if conversion wasn't successful
pub fn float_to_i32(f: f64, function_name: &'static str, parameter_name: &'static str) -> LuaResult<i32> {
    let truncated = f.trunc();
    if truncated.is_nan() || truncated.is_infinite() {
        wrap_err!("{}: {} cannot be NaN nor infinite", function_name, parameter_name)
    } else if truncated < i32::MIN as f64 || truncated > i32::MAX as f64 {
        wrap_err!("{} expected {} to be convertible to i32, but provided float is too big to fit (got: {})", function_name, parameter_name, f)
    } else if truncated == f {
        // SAFETY: just checked nan/infinite/bounds right above
        let i: i32 = unsafe { truncated.to_int_unchecked() };
        Ok(i)
    } else {
        wrap_err!("{} expected {} to be an integer, unexpectedly got a float: {}", function_name, parameter_name, f)
    }
}

/// safely convert float param to u64, giving a good error reason if conversion wasn't successful
pub fn float_to_u64(f: f64, function_name: &'static str, parameter_name: &'static str) -> LuaResult<u64> {
    let truncated = f.trunc();
    if truncated.is_nan() || truncated.is_infinite() {
        wrap_err!("{}: {} cannot be NaN nor infinite", function_name, parameter_name)
    } else if truncated.is_sign_negative() {
        wrap_err!("{}: {} cannot be negative (got: {})", function_name, parameter_name, f)
    } else if truncated > u64::MAX as f64 {
        wrap_err!("{} expected {} to be convertible to u64, but provided float is too big to fit (got: {})", function_name, parameter_name, f)
    } else if truncated == f {
        // SAFETY: just checked nan/infinite/size/negative right above
        let u: u64 = unsafe { truncated.to_int_unchecked() };
        Ok(u)
    } else {
        wrap_err!("{} expected {} to be an integer, unexpectedly got a float: {}", function_name, parameter_name, f)
    }
}

/// Creates table with capacity, clamping upper capacity to `MAX_TABLE_SIZE` for safety
pub fn create_table_with_capacity(luau: &Lua, n_array: usize, n_records: usize) -> LuaResult<LuaTable> {
    let n_array = std::cmp::min(n_array, MAX_TABLE_SIZE);
    let n_records = std::cmp::min(n_records, MAX_TABLE_SIZE);
    // SAFETY: luau.create_table_with_capacity will abort if `capacity` exceeds MAX_TABLE_SIZE (throwing Rust cannot catch foreign exceptions)
    // We clamp `good_prealloc_guess` to MAX_TABLE_SIZE to guarantee safety.
    // This API should be marked unsafe... but isn't.. so we explicitly treat it as unsafe here.
    #[allow(unused_unsafe)]
    unsafe { luau.create_table_with_capacity(n_array, n_records) }
}

pub struct UserDataTypeName {
    inner: Option<String>
}
impl From<&LuaAnyUserData> for UserDataTypeName {
    fn from(ud: &LuaAnyUserData) -> Self {
        Self {
            inner: ud.type_name()
                .unwrap_or(Some("<unable to get type name>".into()))
        }
    }
}
impl From<LuaAnyUserData> for UserDataTypeName {
    fn from(ud: LuaAnyUserData) -> Self {
        Self {
            inner: ud.type_name()
                .unwrap_or(Some("<unable to get type name>".into()))
        }
    }
}

impl std::fmt::Display for UserDataTypeName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.inner.as_deref().unwrap_or("<unknown userdata type>"))
    }
}

/// Borrow helper trait for immutable userdata.
///
/// Borrowing immutable ud is just a tag check + pointer cast, so this isn't expensive
pub trait Borrowable: WrappedUserData {
    fn display_name() -> &'static str;

    /// Borrows Self type from `ud` if it is one
    fn borrow(ud: &LuaAnyUserData) -> Option<mluau::UnbackedTypedRef<'_, Wrapped<Self>>> {
        ud.borrow::<Wrapped<Self>>()
    }

    /// Borrows Self type from `ud` or gives type name for error message if it can't
    fn try_borrow(ud: &LuaAnyUserData) -> Result<mluau::UnbackedTypedRef<'_, Wrapped<Self>>, UserDataTypeName> {
        if let Some(got_it) = Self::borrow(ud) {
            Ok(got_it)
        } else {
            Err(UserDataTypeName::from(ud))
        }
    }

    /// Borrows Self type out of `ud` (keeping it alive) or gives type name for error message if it can't
    fn borrowed(ud: LuaAnyUserData) -> Result<LuaUserDataRef<Wrapped<Self>>, UserDataTypeName> {
        // cloning an AnyUserData is just a refcount bump
        if let Some(got_it) = ud.clone().into::<Wrapped<Self>>() {
            Ok(got_it)
        } else {
            Err(UserDataTypeName::from(ud))
        }
    }

    /// Borrows and then clones Self type of ud; gives type name for error message if it can't
    fn cloned(ud: LuaAnyUserData) -> Result<Self, UserDataTypeName>
        where Self: Clone
    {
        match Self::try_borrow(&ud) {
            Ok(got_it) => Ok(got_it.0.clone()),
            Err(name) => Err(name),
        }
    }

    fn expect_borrowed(
        ud: LuaAnyUserData,
        parameter_name: &'static str,
        function_name: &'static str
    ) -> LuaResult<LuaUserDataRef<Wrapped<Self>>> {
        match Self::borrowed(ud) {
            Ok(got_it) => Ok(got_it),
            Err(name) => {
                let expected = Self::display_name();
                wrap_err!("{}: expected {} to be a {}, but got the wrong type of userdata: {}", function_name, parameter_name, expected, name)
            }
        }
    }

    fn expect_cloned(
        ud: LuaAnyUserData,
        parameter_name: &'static str,
        function_name: &'static str
    ) -> LuaResult<Self>
        where Self: Clone
    {
        match Self::cloned(ud) {
            Ok(got_it) => Ok(got_it),
            Err(name) => {
                let expected = Self::display_name();
                wrap_err!("{}: expected {} to be a {}, but got the wrong type of userdata: {}", function_name, parameter_name, expected, name)
            }
        }
    }

    fn expect_cloned_or_nil(
        ud: LuaAnyUserData,
        parameter_name: &'static str,
        function_name: &'static str
    ) -> LuaResult<Self>
        where Self: Clone
    {
        match Self::cloned(ud) {
            Ok(got_it) => Ok(got_it),
            Err(name) => {
                let expected = Self::display_name();
                wrap_err!("{}: expected {} to be a {} or nil, but got the wrong type of userdata: {}", function_name, parameter_name, expected, name)
            }
        }
    }

    fn into_userdata(self, luau: &Lua) -> LuaValueResult {
        Ok(LuaValue::UserData(luau.create_wrapped_userdata(self)?))
    }
}

#[macro_export]
macro_rules! wrap_method {
    ($method:expr) => {{
        |lua, this, args| $method(lua, &this, args)
    }};
}