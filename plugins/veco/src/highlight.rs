//! Zero-dependency syntax highlighter emitting theme-aware `.hl-*` spans matching `veco.css`.

pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn span(cls: &str, text: &str) -> String {
    format!(r#"<span class="{cls}">{}</span>"#, html_escape(text))
}

pub fn detect_language(path_or_lang: &str) -> &'static str {
    let raw = path_or_lang.trim().to_ascii_lowercase();
    if raw.is_empty() {
        return "";
    }
    if let Some(mapped) = map_lang_token(&raw) {
        return mapped;
    }
    let base = raw.rsplit('/').next().unwrap_or(&raw);
    if base == "flake.lock" {
        return "json";
    }
    if base == "cargo.lock" {
        return "toml";
    }
    if let Some((_, ext)) = base.rsplit_once('.') {
        return map_lang_token(ext).unwrap_or("");
    }
    ""
}

fn map_lang_token(tok: &str) -> Option<&'static str> {
    Some(match tok {
        "rs" | "rust" => "rust",
        "nix" => "nix",
        "ts" | "tsx" | "mts" | "cts" | "typescript" => "ts",
        "js" | "jsx" | "mjs" | "cjs" | "javascript" => "js",
        "lua" => "lua",
        "go" | "golang" => "go",
        "py" | "python" => "python",
        "sh" | "bash" | "zsh" | "shell" => "sh",
        "toml" => "toml",
        "json" | "jsonc" => "json",
        "yml" | "yaml" => "yaml",
        "css" => "css",
        "html" | "htm" | "xml" | "svg" => "html",
        "md" | "markdown" => "markdown",
        "fol" => "fol",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" => "cpp",
        _ => return None,
    })
}

pub fn lang_display_name(lang: &str) -> &'static str {
    match lang {
        "rust" => "Rust",
        "nix" => "Nix",
        "ts" => "TypeScript",
        "js" => "JavaScript",
        "lua" => "Lua",
        "go" => "Go",
        "python" => "Python",
        "sh" => "Shell",
        "toml" => "TOML",
        "json" => "JSON",
        "yaml" => "YAML",
        "css" => "CSS",
        "html" => "HTML",
        "markdown" => "Markdown",
        "fol" => "FOL",
        "c" => "C",
        "cpp" => "C++",
        _ => "Text",
    }
}

fn is_keyword(lang: &str, word: &str) -> bool {
    match lang {
        "rust" => matches!(
            word,
            "as" | "async"
                | "await"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "dyn"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
        ),
        "nix" => matches!(
            word,
            "assert"
                | "builtins"
                | "derivation"
                | "else"
                | "false"
                | "if"
                | "import"
                | "in"
                | "inherit"
                | "let"
                | "null"
                | "or"
                | "rec"
                | "then"
                | "true"
                | "with"
        ),
        "ts" => matches!(
            word,
            "abstract"
                | "as"
                | "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "debugger"
                | "declare"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "enum"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "from"
                | "function"
                | "if"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "interface"
                | "is"
                | "keyof"
                | "let"
                | "namespace"
                | "new"
                | "null"
                | "of"
                | "override"
                | "private"
                | "protected"
                | "public"
                | "readonly"
                | "return"
                | "satisfies"
                | "static"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "type"
                | "typeof"
                | "undefined"
                | "var"
                | "void"
                | "while"
                | "yield"
        ),
        "js" => matches!(
            word,
            "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "debugger"
                | "default"
                | "delete"
                | "do"
                | "else"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "from"
                | "function"
                | "if"
                | "import"
                | "in"
                | "instanceof"
                | "let"
                | "new"
                | "null"
                | "of"
                | "return"
                | "static"
                | "super"
                | "switch"
                | "this"
                | "throw"
                | "true"
                | "try"
                | "typeof"
                | "undefined"
                | "var"
                | "void"
                | "while"
                | "yield"
        ),
        "lua" => matches!(
            word,
            "and"
                | "break"
                | "do"
                | "else"
                | "elseif"
                | "end"
                | "false"
                | "for"
                | "function"
                | "goto"
                | "if"
                | "in"
                | "local"
                | "nil"
                | "not"
                | "or"
                | "repeat"
                | "return"
                | "then"
                | "true"
                | "until"
                | "while"
        ),
        "go" => matches!(
            word,
            "break"
                | "case"
                | "chan"
                | "const"
                | "continue"
                | "default"
                | "defer"
                | "else"
                | "fallthrough"
                | "false"
                | "for"
                | "func"
                | "go"
                | "goto"
                | "if"
                | "import"
                | "interface"
                | "iota"
                | "map"
                | "nil"
                | "package"
                | "range"
                | "return"
                | "select"
                | "struct"
                | "switch"
                | "true"
                | "type"
                | "var"
        ),
        "python" => matches!(
            word,
            "and"
                | "as"
                | "assert"
                | "async"
                | "await"
                | "break"
                | "class"
                | "continue"
                | "def"
                | "del"
                | "elif"
                | "else"
                | "except"
                | "False"
                | "finally"
                | "for"
                | "from"
                | "global"
                | "if"
                | "import"
                | "in"
                | "is"
                | "lambda"
                | "match"
                | "case"
                | "None"
                | "nonlocal"
                | "not"
                | "or"
                | "pass"
                | "raise"
                | "return"
                | "True"
                | "try"
                | "while"
                | "with"
                | "yield"
        ),
        "sh" => matches!(
            word,
            "case"
                | "do"
                | "done"
                | "elif"
                | "else"
                | "esac"
                | "export"
                | "false"
                | "fi"
                | "for"
                | "function"
                | "if"
                | "in"
                | "local"
                | "readonly"
                | "return"
                | "select"
                | "set"
                | "shift"
                | "then"
                | "true"
                | "unset"
                | "until"
                | "while"
        ),
        "toml" => matches!(word, "true" | "false"),
        "json" => matches!(word, "true" | "false" | "null"),
        "yaml" => matches!(word, "true" | "false" | "null" | "yes" | "no"),
        "fol" => matches!(
            word,
            "ali"
                | "and"
                | "as"
                | "break"
                | "const"
                | "continue"
                | "def"
                | "else"
                | "enum"
                | "exp"
                | "false"
                | "for"
                | "fun"
                | "if"
                | "imp"
                | "impl"
                | "in"
                | "is"
                | "let"
                | "log"
                | "loop"
                | "match"
                | "mod"
                | "mut"
                | "nil"
                | "none"
                | "not"
                | "obj"
                | "or"
                | "pkg"
                | "pro"
                | "pub"
                | "rec"
                | "ref"
                | "return"
                | "self"
                | "std"
                | "struct"
                | "trait"
                | "true"
                | "typ"
                | "use"
                | "val"
                | "var"
                | "when"
                | "while"
        ),
        "c" | "cpp" => matches!(
            word,
            "auto"
                | "break"
                | "case"
                | "class"
                | "const"
                | "constexpr"
                | "continue"
                | "default"
                | "do"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "for"
                | "if"
                | "inline"
                | "namespace"
                | "new"
                | "nullptr"
                | "public"
                | "private"
                | "protected"
                | "return"
                | "sizeof"
                | "static"
                | "struct"
                | "switch"
                | "template"
                | "true"
                | "typedef"
                | "typename"
                | "union"
                | "using"
                | "virtual"
                | "void"
                | "volatile"
                | "while"
        ),
        _ => false,
    }
}

fn is_builtin_type(lang: &str, word: &str) -> bool {
    match lang {
        "rust" => matches!(
            word,
            "bool"
                | "char"
                | "f32"
                | "f64"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "str"
                | "u8"
                | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "Self"
                | "String"
                | "Vec"
                | "Option"
                | "Result"
                | "Box"
                | "Arc"
                | "Rc"
                | "HashMap"
                | "HashSet"
                | "BTreeMap"
                | "BTreeSet"
                | "Path"
                | "PathBuf"
        ),
        "ts" => matches!(
            word,
            "any"
                | "bigint"
                | "boolean"
                | "never"
                | "number"
                | "object"
                | "string"
                | "symbol"
                | "unknown"
                | "void"
                | "Array"
                | "Map"
                | "Promise"
                | "Readonly"
                | "ReadonlyArray"
                | "ReadonlySet"
                | "Record"
                | "Set"
                | "Partial"
                | "Required"
                | "Omit"
                | "Pick"
                | "Error"
                | "RegExp"
                | "Date"
                | "URL"
        ),
        "js" => matches!(
            word,
            "Array"
                | "BigInt"
                | "Boolean"
                | "Date"
                | "Error"
                | "Map"
                | "Math"
                | "Number"
                | "Object"
                | "Promise"
                | "RegExp"
                | "Set"
                | "String"
                | "Symbol"
                | "URL"
                | "JSON"
        ),
        "go" => matches!(
            word,
            "any"
                | "bool"
                | "byte"
                | "comparable"
                | "complex64"
                | "complex128"
                | "error"
                | "float32"
                | "float64"
                | "int"
                | "int8"
                | "int16"
                | "int32"
                | "int64"
                | "rune"
                | "string"
                | "uint"
                | "uint8"
                | "uint16"
                | "uint32"
                | "uint64"
                | "uintptr"
        ),
        "python" => matches!(
            word,
            "bool"
                | "bytes"
                | "bytearray"
                | "complex"
                | "dict"
                | "float"
                | "frozenset"
                | "int"
                | "list"
                | "object"
                | "range"
                | "set"
                | "str"
                | "tuple"
                | "type"
                | "Any"
                | "Optional"
                | "Union"
                | "Callable"
        ),
        "fol" => matches!(
            word,
            "int"
                | "flt"
                | "str"
                | "bol"
                | "chr"
                | "vec"
                | "seq"
                | "map"
                | "set"
                | "opt"
                | "err"
                | "any"
                | "non"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "u8"
                | "u16"
                | "u32"
                | "u64"
                | "f32"
                | "f64"
        ),
        "c" | "cpp" => matches!(
            word,
            "int"
                | "long"
                | "short"
                | "char"
                | "float"
                | "double"
                | "bool"
                | "size_t"
                | "uint8_t"
                | "uint16_t"
                | "uint32_t"
                | "uint64_t"
                | "int32_t"
                | "int64_t"
        ),
        _ => false,
    }
}

fn has_slash_comment(lang: &str) -> bool {
    matches!(
        lang,
        "rust" | "ts" | "js" | "go" | "fol" | "css" | "c" | "cpp"
    )
}

fn has_hash_comment(lang: &str) -> bool {
    matches!(lang, "nix" | "sh" | "python" | "toml" | "yaml" | "fol")
}

fn has_single_quote_str(lang: &str) -> bool {
    matches!(
        lang,
        "ts" | "js" | "lua" | "python" | "sh" | "toml" | "yaml" | "css" | "html" | "fol" | "nix"
    )
}

fn has_backtick_str(lang: &str) -> bool {
    matches!(lang, "ts" | "js" | "go" | "sh")
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_pascal_case(word: &str) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase()
        && word.chars().all(is_ident_char)
        && word.chars().any(|c| c.is_ascii_lowercase())
}

fn read_quoted(chars: &[char], start: usize, quote: char) -> usize {
    let mut i = start + 1;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && quote != '`' {
            i = (i + 2).min(chars.len());
            continue;
        }
        if ch == quote {
            return i + 1;
        }
        i += 1;
    }
    chars.len()
}

fn read_number(chars: &[char], start: usize, lang: &str) -> usize {
    let mut i = start;
    if i + 1 < chars.len() && chars[i] == '0' && matches!(chars[i + 1], 'x' | 'X') {
        i += 2;
        while i < chars.len() && (chars[i].is_ascii_hexdigit() || chars[i] == '_') {
            i += 1;
        }
    } else if i + 1 < chars.len() && chars[i] == '0' && matches!(chars[i + 1], 'b' | 'B') {
        i += 2;
        while i < chars.len() && matches!(chars[i], '0' | '1' | '_') {
            i += 1;
        }
    } else if i + 1 < chars.len() && chars[i] == '0' && matches!(chars[i + 1], 'o' | 'O') {
        i += 2;
        while i < chars.len() && (matches!(chars[i], '0'..='7' | '_')) {
            i += 1;
        }
    } else {
        while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
            i += 1;
        }
        if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                i += 1;
            }
        }
        if i + 1 < chars.len() && matches!(chars[i], 'e' | 'E') {
            let mut j = i + 1;
            if j < chars.len() && matches!(chars[j], '+' | '-') {
                j += 1;
            }
            if j < chars.len() && chars[j].is_ascii_digit() {
                i = j;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') {
                    i += 1;
                }
            }
        }
    }
    if lang == "rust" && i < chars.len() && is_ident_start(chars[i]) {
        let mut end = i;
        while end < chars.len() && is_ident_char(chars[end]) {
            end += 1;
        }
        let suffix: String = chars[i..end].iter().collect();
        if matches!(
            suffix.as_str(),
            "u8" | "u16"
                | "u32"
                | "u64"
                | "u128"
                | "usize"
                | "i8"
                | "i16"
                | "i32"
                | "i64"
                | "i128"
                | "isize"
                | "f32"
                | "f64"
        ) {
            i = end;
        }
    } else if lang == "css" && i < chars.len() {
        if chars[i] == '%' {
            i += 1;
        } else if chars[i].is_ascii_alphabetic() {
            let mut end = i;
            while end < chars.len() && chars[end].is_ascii_alphabetic() {
                end += 1;
            }
            let unit: String = chars[i..end].iter().collect();
            if matches!(
                unit.as_str(),
                "px" | "rem"
                    | "em"
                    | "vh"
                    | "vw"
                    | "dvh"
                    | "dvw"
                    | "ch"
                    | "ms"
                    | "s"
                    | "deg"
                    | "fr"
            ) {
                i = end;
            }
        }
    }
    i
}

fn slice_str(chars: &[char], a: usize, b: usize) -> String {
    chars[a..b].iter().collect()
}

fn highlight_html_line(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len() + 16);
    let mut i = 0;
    while i < chars.len() {
        if i + 4 <= chars.len() && slice_str(&chars, i, i + 4) == "<!--" {
            let mut stop = chars.len();
            let mut j = i + 4;
            while j + 3 <= chars.len() {
                if chars[j] == '-' && chars[j + 1] == '-' && chars[j + 2] == '>' {
                    stop = j + 3;
                    break;
                }
                j += 1;
            }
            out.push_str(&span("hl-com", &slice_str(&chars, i, stop)));
            i = stop;
            continue;
        }
        if chars[i] == '<' {
            let prefix_len = if i + 1 < chars.len() && chars[i + 1] == '/' {
                2
            } else {
                1
            };
            let name_start = i + prefix_len;
            if name_start < chars.len() && chars[name_start].is_ascii_alphabetic() {
                let mut name_end = name_start + 1;
                while name_end < chars.len()
                    && (chars[name_end].is_ascii_alphanumeric()
                        || matches!(chars[name_end], ':' | '_' | '-'))
                {
                    name_end += 1;
                }
                out.push_str(&html_escape(&slice_str(&chars, i, name_start)));
                out.push_str(&span("hl-kw", &slice_str(&chars, name_start, name_end)));
                i = name_end;
                while i < chars.len() && chars[i] != '>' {
                    if matches!(chars[i], '"' | '\'') {
                        let end = read_quoted(&chars, i, chars[i]);
                        out.push_str(&span("hl-str", &slice_str(&chars, i, end)));
                        i = end;
                        continue;
                    }
                    if chars[i].is_ascii_alphabetic() || matches!(chars[i], '_' | ':') {
                        let mut a_end = i + 1;
                        while a_end < chars.len()
                            && (chars[a_end].is_ascii_alphanumeric()
                                || matches!(chars[a_end], '_' | '.' | ':' | '-'))
                        {
                            a_end += 1;
                        }
                        let mut k = a_end;
                        while k < chars.len() && chars[k].is_whitespace() {
                            k += 1;
                        }
                        if k < chars.len() && chars[k] == '=' {
                            out.push_str(&span("hl-attr", &slice_str(&chars, i, a_end)));
                            i = a_end;
                            continue;
                        }
                    }
                    out.push_str(&html_escape(&chars[i].to_string()));
                    i += 1;
                }
                if i < chars.len() {
                    out.push_str(&html_escape(&chars[i].to_string()));
                    i += 1;
                }
                continue;
            }
        }
        out.push_str(&html_escape(&chars[i].to_string()));
        i += 1;
    }
    out
}

fn highlight_markdown_line(line: &str) -> String {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        let hashes = trimmed.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            return span("hl-kw", line);
        }
    }
    if trimmed.starts_with("```") {
        return span("hl-attr", line);
    }
    if trimmed.starts_with('>') {
        return span("hl-com", line);
    }
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len() + 16);
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`'
            && let Some(rel) = chars[i + 1..].iter().position(|&c| c == '`')
        {
            let end = i + 1 + rel + 1;
            out.push_str(&span("hl-str", &slice_str(&chars, i, end)));
            i = end;
            continue;
        }
        out.push_str(&html_escape(&chars[i].to_string()));
        i += 1;
    }
    out
}

fn highlight_json_line(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len() + 16);
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            out.push_str(&span("hl-com", &slice_str(&chars, i, chars.len())));
            break;
        }
        if ch == '"' {
            let end = read_quoted(&chars, i, '"');
            let mut k = end;
            while k < chars.len() && chars[k].is_whitespace() {
                k += 1;
            }
            let cls = if k < chars.len() && chars[k] == ':' {
                "hl-kw"
            } else {
                "hl-str"
            };
            out.push_str(&span(cls, &slice_str(&chars, i, end)));
            i = end;
            continue;
        }
        if (ch == '-' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit())
            || ch.is_ascii_digit()
        {
            let num_start = if ch == '-' { i + 1 } else { i };
            let end = read_number(&chars, num_start, "json");
            out.push_str(&span("hl-num", &slice_str(&chars, i, end)));
            i = end;
            continue;
        }
        if is_ident_start(ch) {
            let mut end = i + 1;
            while end < chars.len() && is_ident_char(chars[end]) {
                end += 1;
            }
            let word = slice_str(&chars, i, end);
            if is_keyword("json", &word) {
                out.push_str(&span("hl-kw", &word));
            } else {
                out.push_str(&html_escape(&word));
            }
            i = end;
            continue;
        }
        out.push_str(&html_escape(&ch.to_string()));
        i += 1;
    }
    out
}

fn highlight_toml_or_yaml_line(line: &str, lang: &str) -> String {
    let lead_len = line.len() - line.trim_start().len();
    let lead = &line[..lead_len];
    let rest = &line[lead_len..];
    if rest.is_empty() {
        return html_escape(line);
    }
    if rest.starts_with('#') {
        return format!("{}{}", html_escape(lead), span("hl-com", rest));
    }
    if lang == "toml"
        && rest.starts_with('[')
        && let Some(close) = rest.find(']')
    {
        let sec_end = if rest.as_bytes().get(close + 1) == Some(&b']') {
            close + 2
        } else {
            close + 1
        };
        let tail = &rest[sec_end..];
        let after = if let Some(ci) = tail.find('#') {
            format!(
                "{}{}",
                html_escape(&tail[..ci]),
                span("hl-com", &tail[ci..])
            )
        } else {
            html_escape(tail)
        };
        return format!(
            "{}{}{}",
            html_escape(lead),
            span("hl-attr", &rest[..sec_end]),
            after
        );
    }

    let mut out = html_escape(lead);
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;

    if lang == "toml" {
        let mut k = 0;
        while k < chars.len()
            && (chars[k].is_ascii_alphanumeric() || matches!(chars[k], '_' | '.' | '-'))
        {
            k += 1;
        }
        if k > 0 {
            let mut eq = k;
            while eq < chars.len() && chars[eq].is_whitespace() {
                eq += 1;
            }
            if eq < chars.len() && chars[eq] == '=' {
                out.push_str(&span("hl-kw", &slice_str(&chars, 0, k)));
                out.push_str(&html_escape(&slice_str(&chars, k, eq + 1)));
                i = eq + 1;
            }
        }
    } else {
        let mut start_k = 0;
        if chars.first() == Some(&'-') {
            start_k = 1;
            while start_k < chars.len() && chars[start_k].is_whitespace() {
                start_k += 1;
            }
        }
        let mut k = start_k;
        while k < chars.len()
            && (chars[k].is_ascii_alphanumeric() || matches!(chars[k], '_' | '.' | '-'))
        {
            k += 1;
        }
        if k > start_k {
            let mut col = k;
            while col < chars.len() && chars[col].is_whitespace() {
                col += 1;
            }
            if col < chars.len()
                && chars[col] == ':'
                && (col + 1 == chars.len() || chars[col + 1].is_whitespace())
            {
                if start_k > 0 {
                    out.push_str(&html_escape(&slice_str(&chars, 0, start_k)));
                }
                out.push_str(&span("hl-kw", &slice_str(&chars, start_k, k)));
                out.push_str(&html_escape(&slice_str(&chars, k, col + 1)));
                i = col + 1;
            }
        }
    }

    while i < chars.len() {
        let ch = chars[i];
        if ch == '#' {
            out.push_str(&span("hl-com", &slice_str(&chars, i, chars.len())));
            break;
        }
        if matches!(ch, '"' | '\'') {
            let end = read_quoted(&chars, i, ch);
            out.push_str(&span("hl-str", &slice_str(&chars, i, end)));
            i = end;
            continue;
        }
        if ch.is_ascii_digit() && (i == 0 || !is_ident_char(chars[i - 1])) {
            let end = read_number(&chars, i, lang);
            out.push_str(&span("hl-num", &slice_str(&chars, i, end)));
            i = end;
            continue;
        }
        if is_ident_start(ch) {
            let mut end = i + 1;
            while end < chars.len() && is_ident_char(chars[end]) {
                end += 1;
            }
            let word = slice_str(&chars, i, end);
            if is_keyword(lang, &word) {
                out.push_str(&span("hl-kw", &word));
            } else {
                out.push_str(&html_escape(&word));
            }
            i = end;
            continue;
        }
        out.push_str(&html_escape(&ch.to_string()));
        i += 1;
    }
    out
}

/// Tokenizes and HTML-escapes a single source line into `.hl-*` spans.
pub fn highlight_line(line: &str, lang: &str) -> String {
    if line.is_empty() {
        return String::new();
    }
    let resolved = detect_language(lang);
    if resolved.is_empty() {
        return html_escape(line);
    }
    match resolved {
        "html" => return highlight_html_line(line),
        "markdown" => return highlight_markdown_line(line),
        "json" => return highlight_json_line(line),
        "toml" | "yaml" => return highlight_toml_or_yaml_line(line, resolved),
        _ => {}
    }

    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len() + 32);
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied().unwrap_or('\0');

        if has_slash_comment(resolved) && ch == '/' && next == '/' {
            out.push_str(&span("hl-com", &slice_str(&chars, i, chars.len())));
            break;
        }
        if has_slash_comment(resolved) && ch == '/' && next == '*' {
            let mut stop = chars.len();
            let mut j = i + 2;
            while j + 1 < chars.len() {
                if chars[j] == '*' && chars[j + 1] == '/' {
                    stop = j + 2;
                    break;
                }
                j += 1;
            }
            out.push_str(&span("hl-com", &slice_str(&chars, i, stop)));
            i = stop;
            continue;
        }
        if resolved == "lua" && ch == '-' && next == '-' {
            out.push_str(&span("hl-com", &slice_str(&chars, i, chars.len())));
            break;
        }
        if has_hash_comment(resolved) && ch == '#' {
            out.push_str(&span("hl-com", &slice_str(&chars, i, chars.len())));
            break;
        }
        if resolved == "rust"
            && ch == '#'
            && (next == '[' || (next == '!' && chars.get(i + 2) == Some(&'[')))
        {
            let stop = chars[i..]
                .iter()
                .position(|&c| c == ']')
                .map(|p| i + p + 1)
                .unwrap_or(chars.len());
            out.push_str(&span("hl-attr", &slice_str(&chars, i, stop)));
            i = stop;
            continue;
        }
        if ch == '@'
            && is_ident_start(next)
            && matches!(resolved, "python" | "ts" | "js" | "css" | "fol")
        {
            let mut end = i + 2;
            while end < chars.len()
                && (is_ident_char(chars[end]) || (resolved == "css" && chars[end] == '-'))
            {
                end += 1;
            }
            out.push_str(&span("hl-attr", &slice_str(&chars, i, end)));
            i = end;
            continue;
        }
        if resolved == "sh" && ch == '$' {
            if next == '{' {
                let stop = chars[i + 2..]
                    .iter()
                    .position(|&c| c == '}')
                    .map(|p| i + 2 + p + 1)
                    .unwrap_or(chars.len());
                out.push_str(&span("hl-attr", &slice_str(&chars, i, stop)));
                i = stop;
                continue;
            }
            if is_ident_start(next) || matches!(next, '0'..='9' | '?' | '*' | '@' | '#' | '$' | '-')
            {
                let mut end = i + 2;
                if is_ident_start(next) {
                    while end < chars.len() && is_ident_char(chars[end]) {
                        end += 1;
                    }
                }
                out.push_str(&span("hl-attr", &slice_str(&chars, i, end)));
                i = end;
                continue;
            }
        }
        if ch == '"' {
            let end = read_quoted(&chars, i, '"');
            out.push_str(&span("hl-str", &slice_str(&chars, i, end)));
            i = end;
            continue;
        }
        if ch == '`' && has_backtick_str(resolved) {
            let end = read_quoted(&chars, i, '`');
            out.push_str(&span("hl-str", &slice_str(&chars, i, end)));
            i = end;
            continue;
        }
        if ch == '\'' {
            if resolved == "rust" {
                if let Some(end) = match_rust_char_lit(&chars, i) {
                    out.push_str(&span("hl-str", &slice_str(&chars, i, end)));
                    i = end;
                    continue;
                }
                if is_ident_start(next) {
                    let mut end = i + 2;
                    while end < chars.len() && is_ident_char(chars[end]) {
                        end += 1;
                    }
                    out.push_str(&span("hl-ty", &slice_str(&chars, i, end)));
                    i = end;
                    continue;
                }
            } else if resolved == "go" {
                if let Some(end) = match_simple_char_lit(&chars, i) {
                    out.push_str(&span("hl-str", &slice_str(&chars, i, end)));
                    i = end;
                    continue;
                }
            } else if has_single_quote_str(resolved) {
                let end = read_quoted(&chars, i, '\'');
                out.push_str(&span("hl-str", &slice_str(&chars, i, end)));
                i = end;
                continue;
            }
        }
        if ch.is_ascii_digit() && (i == 0 || !is_ident_char(chars[i - 1])) {
            let end = read_number(&chars, i, resolved);
            out.push_str(&span("hl-num", &slice_str(&chars, i, end)));
            i = end;
            continue;
        }
        if resolved == "css" && ch == '-' && next == '-' {
            let mut end = i + 2;
            while end < chars.len() && (is_ident_char(chars[end]) || chars[end] == '-') {
                end += 1;
            }
            out.push_str(&span("hl-attr", &slice_str(&chars, i, end)));
            i = end;
            continue;
        }
        if is_ident_start(ch) {
            let mut end = i + 1;
            let allow_hyphen = matches!(resolved, "css" | "nix");
            while end < chars.len()
                && (is_ident_char(chars[end]) || (allow_hyphen && chars[end] == '-'))
            {
                end += 1;
            }
            let word = slice_str(&chars, i, end);
            if resolved == "rust"
                && chars.get(end) == Some(&'!')
                && chars.get(end + 1) != Some(&'=')
            {
                out.push_str(&span("hl-attr", &format!("{word}!")));
                i = end + 1;
                continue;
            }
            if resolved == "css" {
                let mut k = end;
                while k < chars.len() && chars[k].is_whitespace() {
                    k += 1;
                }
                if chars.get(k) == Some(&':') && chars.get(k + 1) != Some(&':') {
                    out.push_str(&span("hl-kw", &word));
                    i = end;
                    continue;
                }
            }
            if is_keyword(resolved, &word) {
                out.push_str(&span("hl-kw", &word));
            } else if is_builtin_type(resolved, &word)
                || (!matches!(resolved, "css" | "sh") && is_pascal_case(&word))
            {
                out.push_str(&span("hl-ty", &word));
            } else if chars.get(end) == Some(&'(') {
                out.push_str(&span("hl-fn", &word));
            } else {
                out.push_str(&html_escape(&word));
            }
            i = end;
            continue;
        }

        out.push_str(&html_escape(&ch.to_string()));
        i += 1;
    }

    out
}

fn match_simple_char_lit(chars: &[char], i: usize) -> Option<usize> {
    if i + 2 < chars.len() && chars[i + 1] != '\'' && chars[i + 1] != '\\' && chars[i + 2] == '\'' {
        return Some(i + 3);
    }
    if i + 3 < chars.len() && chars[i + 1] == '\\' && chars[i + 3] == '\'' {
        return Some(i + 4);
    }
    None
}

fn match_rust_char_lit(chars: &[char], i: usize) -> Option<usize> {
    if let Some(end) = match_simple_char_lit(chars, i) {
        return Some(end);
    }
    if i + 5 < chars.len()
        && chars[i + 1] == '\\'
        && chars[i + 2] == 'x'
        && chars[i + 3].is_ascii_hexdigit()
        && chars[i + 4].is_ascii_hexdigit()
        && chars[i + 5] == '\''
    {
        return Some(i + 6);
    }
    if i + 5 < chars.len() && chars[i + 1] == '\\' && chars[i + 2] == 'u' && chars[i + 3] == '{' {
        let mut j = i + 4;
        while j < chars.len() && (chars[j].is_ascii_hexdigit() || chars[j] == '_') {
            j += 1;
        }
        if j > i + 4 && j + 1 < chars.len() && chars[j] == '}' && chars[j + 1] == '\'' {
            return Some(j + 2);
        }
    }
    None
}

/// Highlights a multi-line source block line by line.
pub fn highlight_code(code: &str, lang_or_path: &str) -> String {
    let lang = detect_language(lang_or_path);
    code.replace("\r\n", "\n")
        .split('\n')
        .map(|line| highlight_line(line, lang))
        .collect::<Vec<_>>()
        .join("\n")
}
