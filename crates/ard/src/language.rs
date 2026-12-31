use std::path::Path;

use crate::model::{Error, ErrorCode};
use crate::resume::{command_line, read_args};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rust,
    Python,
    TypeScript,
    Tsx,
    JavaScript,
    Go,
    C,
    Cpp,
    Java,
    CSharp,
    Ruby,
    Kotlin,
    Swift,
    Shell,
    Sql,
    Proto,
    GraphQl,
    Terraform,
    Docker,
    Make,
    Json,
    Yaml,
    Toml,
    Xml,
    Ini,
    Csv,
    Tsv,
    Markdown,
    Mdx,
}

impl Language {
    pub const ALL: [Self; 29] = [
        Self::Rust,
        Self::Python,
        Self::TypeScript,
        Self::Tsx,
        Self::JavaScript,
        Self::Go,
        Self::C,
        Self::Cpp,
        Self::Java,
        Self::CSharp,
        Self::Ruby,
        Self::Kotlin,
        Self::Swift,
        Self::Shell,
        Self::Sql,
        Self::Proto,
        Self::GraphQl,
        Self::Terraform,
        Self::Docker,
        Self::Make,
        Self::Json,
        Self::Yaml,
        Self::Toml,
        Self::Xml,
        Self::Ini,
        Self::Csv,
        Self::Tsv,
        Self::Markdown,
        Self::Mdx,
    ];

    pub fn of(path: &Path) -> Option<Self> {
        match path.file_name()?.to_str()?.rsplit(':').next()? {
            "Cargo.lock" | "poetry.lock" | "uv.lock" | "pdm.lock" | "Pipfile" => {
                return Some(Self::Toml);
            }
            "composer.lock" | "Pipfile.lock" | "deno.lock" | "flake.lock" => {
                return Some(Self::Json);
            }
            ".bashrc" | ".bash_profile" | ".bash_aliases" | ".profile" | ".zshrc" | ".zshenv"
            | ".zprofile" => return Some(Self::Shell),
            ".env" | ".envrc" | ".editorconfig" | ".gitconfig" | ".gitmodules" | ".npmrc"
            | ".flake8" | ".pylintrc" | ".coveragerc" => return Some(Self::Ini),
            "Dockerfile" | "Containerfile" => return Some(Self::Docker),
            "Makefile" | "makefile" | "GNUmakefile" => return Some(Self::Make),
            name if name.starts_with(".env.") => return Some(Self::Ini),
            name if name.starts_with("Dockerfile.") && !name.ends_with(".dockerignore") => {
                return Some(Self::Docker);
            }
            _ => {}
        }
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match extension.as_str() {
            "rs" => Self::Rust,
            "py" | "pyi" | "pyw" => Self::Python,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "js" | "jsx" | "mjs" | "cjs" => Self::JavaScript,
            "go" => Self::Go,
            "c" | "h" => Self::C,
            "cc" | "cpp" | "cxx" | "c++" | "hh" | "hpp" | "hxx" | "h++" | "ipp" | "tpp" | "tcc"
            | "inl" => Self::Cpp,
            "java" => Self::Java,
            "cs" => Self::CSharp,
            "rb" | "rake" | "gemspec" | "ru" => Self::Ruby,
            "kt" | "kts" => Self::Kotlin,
            "swift" => Self::Swift,
            "sh" | "bash" | "zsh" | "ksh" => Self::Shell,
            "sql" | "ddl" | "dml" | "pgsql" | "psql" | "mysql" | "tsql" | "plsql" | "pls"
            | "pks" | "pkb" | "prc" | "hql" => Self::Sql,
            "proto" => Self::Proto,
            "graphql" | "graphqls" | "gql" => Self::GraphQl,
            "tf" | "tofu" | "tfvars" | "hcl" => Self::Terraform,
            "dockerfile" => Self::Docker,
            "mk" | "mak" => Self::Make,
            "json" | "jsonc" | "json5" | "jsonl" | "ndjson" | "geojson" | "webmanifest" => {
                Self::Json
            }
            "yaml" | "yml" => Self::Yaml,
            "toml" => Self::Toml,
            "xml" | "xsd" | "xsl" | "xslt" | "wsdl" | "plist" | "csproj" | "fsproj" | "vbproj"
            | "vcxproj" | "props" | "targets" | "resx" | "svg" | "storyboard" | "xib"
            | "nuspec" | "pom" | "rss" | "atom" | "kml" | "gpx" | "xaml" | "axaml" => Self::Xml,
            "ini" | "cfg" | "properties" | "env" | "desktop" | "service" | "socket" | "timer" => {
                Self::Ini
            }
            "csv" | "psv" => Self::Csv,
            "tsv" | "tab" => Self::Tsv,
            "md" | "markdown" | "mdown" | "mkd" | "mdc" => Self::Markdown,
            "mdx" => Self::Mdx,
            _ => return None,
        })
    }

    pub fn is_told_by(path: &Path) -> bool {
        let words = [
            "atom",
            "desktop",
            "env",
            "pom",
            "properties",
            "props",
            "proto",
            "service",
            "socket",
            "tab",
            "targets",
            "timer",
        ];
        let extension = path.extension().and_then(|extension| extension.to_str());
        let is_word = extension.is_none_or(|extension| words.contains(&extension));
        Self::of(path).is_some() && (!is_word || path.is_file())
    }

    pub fn of_script(line: &str) -> Option<Self> {
        let mut words = line.strip_prefix("#!")?.split_whitespace();
        let name = |word: &str| word.rsplit('/').next().unwrap_or_default().to_owned();
        let mut program = name(words.next()?);
        if program == "env" {
            program = name(words.find(|word| !word.starts_with('-'))?);
        }
        let program = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
        Some(match program {
            "sh" | "bash" | "dash" | "ksh" | "zsh" => Self::Shell,
            "python" => Self::Python,
            "ruby" => Self::Ruby,
            "node" => Self::JavaScript,
            _ => return None,
        })
    }

    pub fn supported(path: &Path) -> Result<Self, Error> {
        Self::of(path)
            .filter(|language| language.is_included())
            .ok_or_else(|| Self::not_supported(path))
    }

    pub fn with_symbols(path: &Path) -> Result<Self, Error> {
        Self::supported(path).and_then(|language| {
            let is_fine = !language.is_data();
            is_fine
                .then_some(language)
                .ok_or_else(|| Self::not_supported(path))
        })
    }

    fn not_supported(path: &Path) -> Error {
        let language = Self::of(path).filter(|language| !language.is_data());
        let what = match (language, path.extension()) {
            (Some(language), _) => format!("this build does not support {}", language.name()),
            (None, Some(extension)) => {
                format!("'.{}' files are not supported", extension.display())
            }
            (None, None) => "files without an extension are not supported".to_owned(),
        };
        let instead = command_line(&read_args(path));
        let instead = instead.map_or(String::new(), |command| format!("; use '{command}'"));
        Error::new(ErrorCode::UnsupportedLanguage, what + &instead)
    }

    pub fn refine(self, path: &Path, text: &str) -> Self {
        let is_header = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("h"));
        let marks = [
            "class ",
            "namespace ",
            "namespace{",
            "template ",
            "template<",
            "using ",
            "public:",
            "protected:",
            "private:",
            "constexpr ",
        ];
        let is_cpp = |line: &str| marks.iter().any(|mark| line.starts_with(mark));
        if is_header
            && Self::Cpp.definition().is_some()
            && text.lines().any(|line| is_cpp(line.trim_start()))
        {
            Self::Cpp
        } else {
            self
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Python => "python",
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::JavaScript => "javascript",
            Self::Go => "go",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::Java => "java",
            Self::CSharp => "csharp",
            Self::Ruby => "ruby",
            Self::Kotlin => "kotlin",
            Self::Swift => "swift",
            Self::Shell => "shell",
            Self::Sql => "sql",
            Self::Proto => "protobuf",
            Self::GraphQl => "graphql",
            Self::Terraform => "terraform",
            Self::Docker => "dockerfile",
            Self::Make => "makefile",
            Self::Json => "json",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
            Self::Xml => "xml",
            Self::Ini => "ini",
            Self::Csv => "csv",
            Self::Tsv => "tsv",
            Self::Markdown => "markdown",
            Self::Mdx => "mdx",
        }
    }

    pub fn is_markdown(self) -> bool {
        matches!(self, Self::Markdown | Self::Mdx)
    }

    pub fn is_code(self) -> bool {
        !self.is_markdown() && !self.is_data()
    }

    pub fn is_data(self) -> bool {
        matches!(
            self,
            Self::Json | Self::Yaml | Self::Toml | Self::Xml | Self::Ini
        ) || self.is_table()
    }

    pub fn is_table(self) -> bool {
        matches!(self, Self::Csv | Self::Tsv)
    }

    pub fn is_secondary(self) -> bool {
        matches!(
            self,
            Self::Sql | Self::Proto | Self::GraphQl | Self::Terraform | Self::Docker | Self::Make
        )
    }

    pub fn may_be_large(self) -> bool {
        self.is_table() || self == Self::Sql
    }

    pub fn noun(self) -> &'static str {
        if self.is_markdown() {
            "section"
        } else if self.is_table() {
            "column"
        } else if self.is_data() {
            "part"
        } else {
            "symbol"
        }
    }

    pub fn is_included(self) -> bool {
        match self {
            Self::Markdown | Self::Mdx => cfg!(feature = "markdown"),
            Self::Json
            | Self::Yaml
            | Self::Toml
            | Self::Xml
            | Self::Ini
            | Self::Csv
            | Self::Tsv => true,
            _ if self.is_secondary() => true,
            _ => self.definition().is_some(),
        }
    }

    pub fn definition(self) -> Option<(tree_sitter::Language, &'static str)> {
        macro_rules! definition {
            ($feature:literal, $grammar:expr, $query:literal) => {{
                #[cfg(feature = $feature)]
                let definition = Some((
                    $grammar.into(),
                    include_str!(concat!("../queries/", $query, ".scm")),
                ));
                #[cfg(not(feature = $feature))]
                let definition = None;
                definition
            }};
        }
        match self {
            Self::Rust => definition!("rust", tree_sitter_rust::LANGUAGE, "rust"),
            Self::Python => definition!("python", tree_sitter_python::LANGUAGE, "python"),
            Self::TypeScript => definition!(
                "typescript",
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
                "typescript"
            ),
            Self::Tsx => definition!(
                "typescript",
                tree_sitter_typescript::LANGUAGE_TSX,
                "typescript"
            ),
            Self::JavaScript => {
                definition!("javascript", tree_sitter_javascript::LANGUAGE, "javascript")
            }
            Self::Go => definition!("go", tree_sitter_go::LANGUAGE, "go"),
            Self::C => definition!("c", tree_sitter_c::LANGUAGE, "c"),
            Self::Cpp => definition!("cpp", tree_sitter_cpp::LANGUAGE, "cpp"),
            Self::Java => definition!("java", tree_sitter_java::LANGUAGE, "java"),
            Self::CSharp => definition!("csharp", tree_sitter_c_sharp::LANGUAGE, "csharp"),
            Self::Ruby => definition!("ruby", tree_sitter_ruby::LANGUAGE, "ruby"),
            Self::Kotlin => definition!("kotlin", tree_sitter_kotlin::LANGUAGE, "kotlin"),
            Self::Swift => definition!("swift", tree_sitter_swift::LANGUAGE, "swift"),
            Self::Shell => definition!("shell", tree_sitter_bash::LANGUAGE, "shell"),
            Self::Json
            | Self::Yaml
            | Self::Toml
            | Self::Xml
            | Self::Ini
            | Self::Csv
            | Self::Tsv
            | Self::Sql
            | Self::Proto
            | Self::GraphQl
            | Self::Terraform
            | Self::Docker
            | Self::Make => None,
            Self::Markdown | Self::Mdx => None,
        }
    }

    pub fn plain_comments_document(self) -> bool {
        matches!(
            self,
            Self::Python | Self::Go | Self::C | Self::Cpp | Self::Ruby | Self::Shell
        )
    }
}
