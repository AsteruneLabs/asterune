pub mod analysis;
pub mod ast;
pub mod builder;
pub mod codegen;
pub mod lexer;
pub mod parser;

#[derive(Clone, Debug)]
pub struct CompileOptions {
    pub optimization_level: u8,
    pub debug_level: u8,
    pub coverage_level: u8,
    pub mutable_globals: Vec<String>,
    pub vector_lib: Option<String>,
    pub vector_ctor: Option<String>,
    pub vector_type: Option<String>,
    pub disabled_builtins: Vec<String>,
}

impl Default for CompileOptions {
    fn default() -> Self {
        CompileOptions {
            optimization_level: 1,
            debug_level: 1,
            coverage_level: 0,
            mutable_globals: Vec::new(),
            vector_lib: None,
            vector_ctor: None,
            vector_type: None,
            disabled_builtins: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompileError {
    pub line: u32,
    pub message: String,
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, ":{}: {}", self.line, self.message)
    }
}

impl std::error::Error for CompileError {}

pub fn compile_checked(source: &[u8], options: &CompileOptions) -> Result<Vec<u8>, CompileError> {
    let chunk = parser::parse(source).map_err(|e| CompileError {
        line: e.location.begin.line + 1,
        message: e.message,
    })?;
    codegen::compile_chunk(&chunk, options).map_err(|e| CompileError {
        line: e.location.begin.line + 1,
        message: e.message,
    })
}

pub fn compile(source: &[u8], options: &CompileOptions) -> Vec<u8> {
    match compile_checked(source, options) {
        Ok(bytecode) => bytecode,
        Err(e) => {
            let mut blob = vec![0u8];
            blob.extend_from_slice(e.to_string().as_bytes());
            blob
        }
    }
}
