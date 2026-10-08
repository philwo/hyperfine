//! Conservative detection of shell syntax in commands run without a shell.

use std::iter::Peekable;
use std::str::CharIndices;

/// Detects the variable assignment at the start of a command like
/// `OMP_NUM_THREADS=8 my_command`.
pub fn starts_with_assignment(command: &str) -> bool {
    let Some(token) = tokenize(command).next() else {
        return false;
    };
    let mut bytes = token.bytes();
    if !bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
    {
        return false;
    }
    for byte in bytes {
        if byte == b'=' {
            return true;
        }
        if !byte.is_ascii_alphanumeric() && byte != b'_' {
            return false;
        }
    }
    false
}

/// Shell syntax that a command run without a shell passes on literally. Each
/// variant holds the word that contains it, without quotes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Syntax {
    /// An operator such as `&&`, `|`, `;`, `&`, or a redirection, standalone
    /// (`>`) or attached to a word (`>/dev/null`, `2>&1`).
    Operator(String),
    /// A parameter or command expansion, such as `$HOME`, `${A}`, `$(cmd)`, or
    /// a backtick; on Windows, where `-S` selects cmd.exe, `%NAME%` of a
    /// defined variable.
    Expansion(String),
    /// A pattern that a shell would expand: a glob, a leading `~`, or braces
    /// such as `{a,b}`. Unix only, since cmd.exe leaves these to programs.
    Pattern(String),
}

impl Syntax {
    /// The word that contains the syntax, without quotes.
    pub fn word(&self) -> &str {
        match self {
            Self::Operator(word) | Self::Expansion(word) | Self::Pattern(word) => word,
        }
    }

    /// Whether the syntax makes a command run differently without a shell
    /// instead of failing, so that it must be rejected up front. Patterns
    /// usually make a command fail, so they only change the failure hint.
    pub fn is_rejected(&self) -> bool {
        !matches!(self, Self::Pattern(_))
    }
}

/// The syntax that `-S` would interpret on this platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flavor {
    /// `sh`, which expands `$` and backticks, globs, and braces.
    Posix,
    /// cmd.exe, which expands `%NAME%` and leaves patterns to programs.
    Cmd,
}

impl Flavor {
    /// Return the flavor of the platform shell.
    fn platform() -> Self {
        if cfg!(windows) {
            Self::Cmd
        } else {
            Self::Posix
        }
    }
}

/// Find shell syntax in the words of a command that no shell would interpret,
/// at most one per word, in command order. Words that an explicitly invoked
/// shell interprets, such as the command string of `sh -c '...'`, are skipped.
/// `is_defined` tells whether a variable is set in the command's environment,
/// because cmd.exe keeps an undefined `%NAME%` as typed.
pub fn find(command: &str, is_defined: impl Fn(&str) -> bool) -> Vec<Syntax> {
    find_in(command, Flavor::platform(), &is_defined)
}

/// Find shell syntax as [`find`] does, for the given shell flavor.
fn find_in(command: &str, flavor: Flavor, is_defined: &dyn Fn(&str) -> bool) -> Vec<Syntax> {
    let tokens: Vec<&str> = tokenize(command).collect();
    let words: Vec<String> = tokens.iter().map(|token| unquote(token)).collect();
    let interpreted = shell_interpreted(&words);
    tokens
        .iter()
        .zip(words)
        .enumerate()
        .filter(|(index, _)| !interpreted.contains(index))
        .filter_map(|(_, (token, word))| {
            Some(match scan(token, flavor, is_defined)? {
                Kind::Operator => Syntax::Operator(word),
                Kind::Expansion => Syntax::Expansion(word),
                Kind::Pattern => Syntax::Pattern(word),
            })
        })
        .collect()
}

/// Whether a command's program is a cmd.exe builtin such as `dir`, which only
/// runs with `-S` on Windows.
pub fn runs_cmd_builtin(command: &str) -> bool {
    const BUILTINS: &[&str] = &[
        "assoc", "break", "call", "cd", "chdir", "cls", "color", "copy", "date", "del", "dir",
        "echo", "endlocal", "erase", "exit", "for", "ftype", "goto", "if", "md", "mkdir", "mklink",
        "move", "path", "pause", "popd", "prompt", "pushd", "rd", "rem", "ren", "rename", "rmdir",
        "set", "setlocal", "shift", "start", "time", "title", "type", "ver", "verify", "vol",
    ];
    tokenize(command)
        .next()
        .is_some_and(|token| BUILTINS.contains(&program_name(&unquote(token)).as_str()))
}

/// The kinds of syntax, from strongest to weakest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Operator,
    Expansion,
    Pattern,
}

/// Return the strongest kind of shell syntax in a token that is neither quoted
/// nor escaped, ignoring the quotes that keep it literal.
fn scan(token: &str, flavor: Flavor, is_defined: &dyn Fn(&str) -> bool) -> Option<Kind> {
    let chars: Vec<char> = token.chars().collect();
    let mut found: Option<Kind> = None;
    let mut found_kind = |kind: Kind| {
        found = Some(found.map_or(kind, |found| found.min(kind)));
    };
    let mut quote = None;
    let (mut bracket, mut brace, mut brace_list) = (false, false, false);
    let mut index = 0;
    while index < chars.len() {
        let character = chars[index];
        let next = chars.get(index + 1).copied();
        match (quote, character) {
            (Some('\''), '\'') => quote = None,
            (Some('\''), _) => {}
            // Like sh and shell_words, a backslash in double quotes escapes
            // only these characters and stays otherwise, so the `%` after it
            // in "C:\%NAME%\win.ini" is still expanded by cmd.exe.
            (Some('"'), '\\') if !next.is_some_and(|next| "$`\"\\\n".contains(next)) => {}
            (_, '\\') => index += 1,
            (Some('"'), '"') => quote = None,
            (None, '\'' | '"') => quote = Some(character),
            (None, '>' | '<' | '|' | ';' | '&') => return Some(Kind::Operator),
            (_, '$') if flavor == Flavor::Posix => {
                if next
                    .is_some_and(|next| next.is_ascii_alphanumeric() || "_{(@*#?$!".contains(next))
                {
                    found_kind(Kind::Expansion);
                }
            }
            (_, '`') if flavor == Flavor::Posix => found_kind(Kind::Expansion),
            (_, '%') if flavor == Flavor::Cmd => {
                // After an undefined %NAME%, cmd.exe continues at its second
                // `%`, which the next iteration checks.
                if let Some(length) = cmd_expansion(&chars[index..], is_defined) {
                    found_kind(Kind::Expansion);
                    index += length - 1;
                }
            }
            (None, '*' | '?') if flavor == Flavor::Posix => found_kind(Kind::Pattern),
            (None, '~') if flavor == Flavor::Posix && index == 0 => found_kind(Kind::Pattern),
            (None, '[') => bracket = true,
            (None, ']') if flavor == Flavor::Posix && bracket => found_kind(Kind::Pattern),
            (None, '{') => brace = true,
            (None, ',') if brace => brace_list = true,
            (None, '.') if brace && next == Some('.') => brace_list = true,
            (None, '}') if flavor == Flavor::Posix && brace_list => found_kind(Kind::Pattern),
            _ => {}
        }
        index += 1;
    }
    found
}

/// Variables that cmd.exe computes when the environment doesn't define them.
const CMD_DYNAMIC_VARIABLES: &[&str] = &[
    "CD",
    "DATE",
    "TIME",
    "RANDOM",
    "ERRORLEVEL",
    "CMDCMDLINE",
    "CMDEXTVERSION",
    "HIGHESTNUMANODENUMBER",
    "__CD__",
    "__APPDIR__",
];

/// Return the length of the expansion that cmd.exe performs for `chars`,
/// which start with `%`: `%NAME%`, or `%NAME:~a,b%` and `%NAME:x=y%` with a
/// modifier. Unlike sh, cmd.exe keeps the text as typed if NAME is undefined,
/// so `date +%H%M` runs the same with and without cmd.exe.
fn cmd_expansion(chars: &[char], is_defined: &dyn Fn(&str) -> bool) -> Option<usize> {
    let end = chars[1..].iter().position(|&c| c == '%')? + 1;
    let name: String = chars[1..end].iter().take_while(|&&c| c != ':').collect();
    let defined = !name.is_empty()
        && (CMD_DYNAMIC_VARIABLES
            .iter()
            .any(|variable| variable.eq_ignore_ascii_case(&name))
            || is_defined(&name));
    defined.then_some(end + 1)
}

/// Remove a token's quotes and escapes, as direct execution does, or keep it
/// if it is malformed.
fn unquote(token: &str) -> String {
    match shell_words::split(token) {
        Ok(words) if words.len() == 1 => words.into_iter().next().unwrap(),
        _ => token.to_owned(),
    }
}

/// Return a program's file name in lowercase, without a directory or `.exe`.
fn program_name(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let name = name.to_ascii_lowercase();
    name.strip_suffix(".exe").map(str::to_owned).unwrap_or(name)
}

/// Return the indices of the words that an explicitly invoked shell
/// interprets: the command string of `sh -c`, or everything after cmd.exe's
/// `/c` or PowerShell's `-Command`. The shell must be the executed program,
/// possibly behind `env`, `nice`, or `taskset`.
fn shell_interpreted(words: &[String]) -> std::ops::Range<usize> {
    let Some(program) = skip_wrappers(words) else {
        return 0..0;
    };
    let options = program + 1;
    match program_name(&words[program]).as_str() {
        "sh" | "bash" | "dash" | "zsh" | "ksh" | "fish" => posix_command_string(words, options),
        "cmd" => {
            // Switches such as /d and /s may precede /c or /k.
            for (index, word) in words.iter().enumerate().skip(options) {
                match word.to_ascii_lowercase().as_str() {
                    "/c" | "/k" => return index + 1..words.len(),
                    switch if switch.starts_with('/') => {}
                    _ => break,
                }
            }
            0..0
        }
        name @ ("powershell" | "pwsh") => powershell_command(words, options, name == "powershell"),
        _ => 0..0,
    }
}

/// Return the index of the program behind any `env`, `nice`, and `taskset`
/// wrappers, or `None` if a wrapper has options that aren't understood.
fn skip_wrappers(words: &[String]) -> Option<usize> {
    let mut index = 0;
    loop {
        let wrapper = program_name(words.get(index)?);
        index += 1;
        match wrapper.as_str() {
            "env" => loop {
                let word = words.get(index)?;
                if word == "-i" || word == "--ignore-environment" {
                    index += 1;
                } else if word == "-u" {
                    index += 2;
                } else if word.starts_with('-') {
                    return None;
                } else if starts_with_assignment(word) {
                    index += 1;
                } else {
                    break;
                }
            },
            "nice" => {
                if words.get(index)? == "-n" {
                    index += 2;
                } else if words[index].starts_with('-') {
                    return None;
                }
            }
            "taskset" => {
                if words.get(index)? == "-a" {
                    index += 1;
                }
                let word = words.get(index)?;
                if word == "-c" {
                    index += 2;
                } else if word.starts_with('-') {
                    return None;
                } else {
                    // A mask such as 0x3.
                    index += 1;
                }
            }
            _ => return Some(index - 1),
        }
    }
}

/// Return the index range of a POSIX shell's command string: the first
/// argument after the options, if they include `-c`. Later words become `$0`
/// and the positional parameters, which the shell doesn't parse.
fn posix_command_string(words: &[String], mut index: usize) -> std::ops::Range<usize> {
    let mut command = false;
    while let Some(word) = words.get(index) {
        if word == "--" || word == "-" {
            index += 1;
            break;
        } else if word == "--command" {
            command = true;
        } else if word.starts_with("--command=") {
            return index..index + 1;
        } else if word == "--rcfile" || word == "--init-file" {
            index += 1;
        } else if word.starts_with("--") {
            // Other long options, such as --norc, take no value.
        } else if word.len() > 1 && (word.starts_with('-') || word.starts_with('+')) {
            // A cluster such as -ec; -o and -O take the next word.
            let letters = &word[1..];
            command |= word.starts_with('-') && letters.contains('c');
            index += letters.chars().filter(|c| matches!(c, 'o' | 'O')).count();
        } else {
            break;
        }
        index += 1;
    }
    if command && index < words.len() {
        index..index + 1
    } else {
        0..0
    }
}

/// Return the index range that PowerShell runs as a command: everything after
/// `-Command`, or after the options for Windows PowerShell, which treats
/// positional arguments as a command while pwsh treats them as a script.
fn powershell_command(
    words: &[String],
    mut index: usize,
    positional_command: bool,
) -> std::ops::Range<usize> {
    const WITH_VALUE: &[&str] = &[
        "configurationname",
        "custompipename",
        "ep",
        "executionpolicy",
        "ex",
        "if",
        "inputformat",
        "o",
        "of",
        "outputformat",
        "settingsfile",
        "v",
        "version",
        "w",
        "wd",
        "windowstyle",
        "workingdirectory",
    ];
    while let Some(word) = words.get(index) {
        let lowercase = word.to_ascii_lowercase();
        let Some(option) = lowercase
            .strip_prefix('-')
            .or_else(|| lowercase.strip_prefix('/'))
        else {
            return if positional_command {
                index..words.len()
            } else {
                0..0
            };
        };
        match option {
            "c" | "command" => return index + 1..words.len(),
            "f" | "file" | "e" | "ec" | "encodedcommand" => return 0..0,
            option if WITH_VALUE.contains(&option) => index += 2,
            _ => index += 1,
        }
    }
    0..0
}

/// Split words while preserving their original quoting and escaping.
///
/// Word boundaries and comments follow the same rules as `shell_words`, which
/// parses commands for direct execution. This tokenizer neither expands shell
/// expressions nor validates balanced quotes; command parsing handles errors.
fn tokenize(command: &str) -> impl Iterator<Item = &str> {
    Tokens {
        command,
        chars: command.char_indices().peekable(),
    }
}

struct Tokens<'a> {
    command: &'a str,
    chars: Peekable<CharIndices<'a>>,
}

impl<'a> Iterator for Tokens<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        // Whitespace, comments, and line continuations cannot start a word.
        let start = loop {
            let &(index, character) = self.chars.peek()?;
            match character {
                ' ' | '\t' | '\n' => {
                    self.chars.next();
                }
                '#' => {
                    for (_, character) in self.chars.by_ref() {
                        if character == '\n' {
                            break;
                        }
                    }
                }
                '\\' if self.chars.clone().nth(1).map(|(_, c)| c) == Some('\n') => {
                    self.chars.next();
                    self.chars.next();
                }
                _ => break index,
            }
        };

        let mut quote = None;
        while let Some((index, character)) = self.chars.next() {
            match (quote, character) {
                (Some('\''), '\'') | (Some('"'), '"') => quote = None,
                (Some('\''), _) => {}
                (_, '\\') => {
                    // Within double quotes, skipping a non-special escaped
                    // character is also safe: it cannot end the quoted word.
                    self.chars.next();
                }
                (Some('"'), _) => {}
                (None, '\'' | '"') => quote = Some(character),
                (None, ' ' | '\t' | '\n') => return Some(&self.command[start..index]),
                _ => {}
            }
        }

        Some(&self.command[start..])
    }
}

#[cfg(test)]
mod tests {
    use super::{find_in, runs_cmd_builtin, starts_with_assignment, tokenize, Flavor, Syntax};

    #[test]
    fn detects_leading_assignments() {
        assert!(starts_with_assignment("A=1 command"));
        assert!(starts_with_assignment("A=$HOME command"));
        assert!(starts_with_assignment("A= command"));
        assert!(starts_with_assignment("_A2='hello world' B=2 command"));
        assert!(starts_with_assignment("A=1"));
        assert!(starts_with_assignment(" # comment\n A=1 command"));

        assert!(!starts_with_assignment(""));
        assert!(!starts_with_assignment("# A=1 command"));
        assert!(!starts_with_assignment("command A=1"));
        assert!(!starts_with_assignment("env A=1 command"));
        assert!(!starts_with_assignment("'A=1' command"));
        assert!(!starts_with_assignment("\"A\"=1 command"));
        assert!(!starts_with_assignment(r"A\=1 command"));
        assert!(!starts_with_assignment("./A=1 command"));
        assert!(!starts_with_assignment("1A=1 command"));
        assert!(!starts_with_assignment("A-B=1 command"));
        assert!(!starts_with_assignment("=1 command"));
        assert!(!starts_with_assignment("A"));
    }

    #[test]
    fn tokenizer_preserves_words_quotes_and_escapes() {
        for (command, expected) in [
            ("", vec![]),
            (" \t\n", vec![]),
            ("  echo\thello\nworld ", vec!["echo", "hello", "world"]),
            (
                r#"echo '' "" 'hello world'"#,
                vec!["echo", "''", "\"\"", "'hello world'"],
            ),
            (
                r#"echo pre'quoted part'"more"post"#,
                vec!["echo", r#"pre'quoted part'"more"post"#],
            ),
            (
                r"echo hello\ world \&\&",
                vec!["echo", r"hello\ world", r"\&\&"],
            ),
            (r#"echo "a\" b" 'a\'"#, vec!["echo", r#""a\" b""#, r"'a\'"]),
            ("echo hello>out", vec!["echo", "hello>out"]),
            (
                "echo café\t&&\n日本語",
                vec!["echo", "café", "&&", "日本語"],
            ),
            ("echo a\r\u{a0}b", vec!["echo", "a\r\u{a0}b"]),
        ] {
            assert_eq!(
                tokenize(command).collect::<Vec<_>>(),
                expected,
                "{command:?}"
            );
        }
    }

    #[test]
    fn tokenizer_handles_comments_and_continuations() {
        for (command, expected) in [
            ("# ignored &&", vec![]),
            (
                "echo # ignored &&\nnext | cat",
                vec!["echo", "next", "|", "cat"],
            ),
            (
                r##"echo a#b \#c "#d" '#e'"##,
                vec!["echo", "a#b", r"\#c", "\"#d\"", "'#e'"],
            ),
            ("\\\n echo \\\n&& more", vec!["echo", "&&", "more"]),
            ("echo hello\\\nworld", vec!["echo", "hello\\\nworld"]),
            ("\\\n# comment\necho", vec!["echo"]),
        ] {
            assert_eq!(
                tokenize(command).collect::<Vec<_>>(),
                expected,
                "{command:?}"
            );
        }
    }

    /// Return the first syntax that `-S` would interpret in a command whose
    /// environment defines PATH, COMSPEC, ProgramFiles(x86), B_1, NAME, and
    /// OS, case-insensitively like Windows.
    fn first(command: &str, flavor: Flavor) -> Option<Syntax> {
        const DEFINED: &[&str] = &["PATH", "COMSPEC", "ProgramFiles(x86)", "B_1", "NAME", "OS"];
        let is_defined = |name: &str| DEFINED.iter().any(|d| d.eq_ignore_ascii_case(name));
        find_in(command, flavor, &is_defined).into_iter().next()
    }

    /// Return the first syntax that `sh` would interpret in a command.
    fn posix(command: &str) -> Option<Syntax> {
        first(command, Flavor::Posix)
    }

    /// Return the first syntax that cmd.exe would interpret in a command.
    fn cmd(command: &str) -> Option<Syntax> {
        first(command, Flavor::Cmd)
    }

    /// Standalone and attached operators are found in command order.
    #[test]
    fn finds_standalone_and_attached_operators() {
        for operator in ["&&", "||", "|", ";", ">", ">>", "<", "&"] {
            let command = format!("echo café\t{operator}\n日本語");
            assert_eq!(posix(&command), Some(Syntax::Operator(operator.into())));
            assert_eq!(cmd(&command), Some(Syntax::Operator(operator.into())));
        }
        for (command, word) in [
            ("echo hi >/dev/null", ">/dev/null"),
            ("make 2>&1", "2>&1"),
            ("make &>log", "&>log"),
            ("cat <in", "<in"),
            ("a|b", "a|b"),
            ("a;b", "a;b"),
            ("true&&false", "true&&false"),
            ("echo hello>out", "hello>out"),
            ("echo 2> out", "2>"),
            ("echo >>> out", ">>>"),
            ("echo a >> out && next", ">>"),
            ("echo # && ignored\nnext | cat", "|"),
            (r#"echo "&&" || next"#, "||"),
            (r"echo \&\& | cat", "|"),
            ("echo\u{a0}&&", "echo\u{a0}&&"),
            (r"echo &\&", "&&"),
            (r#"echo ""&&"#, "&&"),
            ("echo &&''", "&&"),
        ] {
            assert_eq!(
                posix(command),
                Some(Syntax::Operator(word.into())),
                "{command:?}"
            );
        }
        for command in ["echo \\\n&& next", "echo &\\\n& next", "echo &&\\\n next"] {
            assert!(
                matches!(posix(command), Some(Syntax::Operator(_))),
                "{:?}",
                command
            );
        }
    }

    /// Expansions follow the platform shell: `$` for sh, `%NAME%` for cmd.exe.
    #[test]
    fn finds_expansions() {
        for (command, word) in [
            ("echo $HOME", "$HOME"),
            (r#"ls "$HOME/x""#, "$HOME/x"),
            ("echo ${A}", "${A}"),
            ("echo $(date)", "$(date)"),
            ("echo `date`", "`date`"),
            ("echo $1 $@", "$1"),
            ("echo pre$X", "pre$X"),
        ] {
            assert_eq!(
                posix(command),
                Some(Syntax::Expansion(word.into())),
                "{command:?}"
            );
            assert!(posix(command).unwrap().is_rejected());
        }
        for command in ["echo $ 5", "grep a$ file", "echo cost:$", "echo %PATH%"] {
            assert_eq!(posix(command), None, "{command:?}");
        }

        for (command, word) in [
            ("where.exe %COMSPEC%", "%COMSPEC%"),
            ("where.exe %comspec%", "%comspec%"),
            (r#"dir "%ProgramFiles(x86)%\x""#, r"%ProgramFiles(x86)%\x"),
            ("echo a%B_1%c", "a%B_1%c"),
            (r#"type "C:\%NAME%\win.ini""#, r"C:\%NAME%\win.ini"),
            ("echo %OS:~0,3%", "%OS:~0,3%"),
            ("echo %OS:Win=Lin%", "%OS:Win=Lin%"),
            // Dynamic variables that cmd.exe computes itself.
            ("echo %cd%", "%cd%"),
            ("echo %RANDOM%", "%RANDOM%"),
            // An undefined %h% stays, and cmd.exe continues at its second `%`.
            ("echo %h%OS%", "%h%OS%"),
            ("echo %%OS%%", "%%OS%%"),
        ] {
            assert_eq!(
                cmd(command),
                Some(Syntax::Expansion(word.into())),
                "{command:?}"
            );
        }
        for command in [
            "date +%Y-%m-%d",
            "date +%H%M",
            "git log --format=%h%x09%an",
            "curl https://example.com/%E2%80%99",
            "echo %UNDEFINED% %UNDEFINED:~0,3%",
            "echo 100%",
            "echo %1%",
            "echo %%",
            "echo %:~0,3%",
            "echo $HOME `date`",
            "echo '%PATH%'",
        ] {
            assert_eq!(cmd(command), None, "{command:?}");
        }
    }

    /// Globs, a leading tilde, and braces are patterns, which only affect hints.
    #[test]
    fn finds_patterns_on_unix() {
        for (command, word) in [
            ("ls *.txt", "*.txt"),
            ("ls file?.log", "file?.log"),
            ("ls [ab].txt", "[ab].txt"),
            ("cat ~/notes", "~/notes"),
            ("cd ~", "~"),
            ("echo {a,b}", "{a,b}"),
            ("echo x{1..3}", "x{1..3}"),
        ] {
            let syntax = posix(command);
            assert_eq!(syntax, Some(Syntax::Pattern(word.into())), "{command:?}");
            assert!(!syntax.unwrap().is_rejected());
            assert_eq!(cmd(command), None, "{command:?}");
        }
        for command in [
            "test [ -f x ]",
            "echo a~b",
            "find . -exec rm {} +",
            "echo {a}",
            "echo '*' \\? \"[ab]\" '{a,b}'",
        ] {
            assert_eq!(posix(command), None, "{command:?}");
        }

        // An operator outranks an expansion, which outranks a pattern.
        assert_eq!(posix("ls *$X>o"), Some(Syntax::Operator("*$X>o".into())));
        assert_eq!(posix("ls *$X"), Some(Syntax::Expansion("*$X".into())));
    }

    /// Quoted and escaped syntax is passed on literally, as intended.
    #[test]
    fn ignores_quoted_and_escaped_syntax() {
        for command in [
            "echo 'a>b'",
            r"echo a\>b",
            "echo '$HOME'",
            r"echo \$HOME",
            r#"echo "\$HOME""#,
            r#"echo "a>b" "a|b""#,
            r#"echo "&&""#,
            "echo '&&'",
            r"echo \&\&",
            r#"echo '&'"&""#,
            r#"python -c "print(1 > 0)""#,
            r#"echo "escaped \" && still quoted""#,
            "echo # && ignored",
            "echo foo#bar",
            "echo NAME=value",
        ] {
            assert_eq!(posix(command), None, "{command:?}");
            assert_eq!(cmd(command), None, "{command:?}");
        }
    }

    /// An explicitly invoked shell interprets its command string, also behind
    /// env, nice, and taskset.
    #[test]
    fn exempts_what_explicit_shells_interpret() {
        for command in [
            r#"sh -c "echo $HOME >/dev/null""#,
            "bash -ec 'false; echo $?'",
            "taskset -c 0 sh -c 'echo $HOME | cat'",
            "taskset -a 0x3 dash -c 'a && b'",
            "env FOO=1 sh -c 'echo $FOO'",
            "env -i -u X /bin/bash -c 'a && b'",
            "nice -n 5 zsh -c 'a; b'",
            "nice taskset -c 1 env A=1 ksh -c 'a; b'",
            "bash -o pipefail -c 'a | b'",
            "/usr/bin/fish -c 'echo $x'",
            "fish --command='echo $x'",
            "bash --norc -c 'echo ~/*'",
            r#"sh -c -x "echo $X""#,
        ] {
            assert_eq!(posix(command), None, "{command:?}");
        }
        for command in [
            "cmd /d /c echo %PATH%",
            "CMD.EXE /S /C dir > NUL",
            "cmd /k echo a & echo b",
            "pwsh -Command Get-ChildItem | Select-Object -First 1",
            "pwsh -NoProfile -c echo %PATH% > NUL",
            "powershell -ExecutionPolicy Bypass -command echo a; echo b",
            "powershell Get-Date | Out-Null",
        ] {
            assert_eq!(cmd(command), None, "{command:?}");
        }
    }

    /// Syntax that no shell interprets is still found.
    #[test]
    fn checks_words_that_no_shell_interprets() {
        for (command, syntax) in [
            ("echo sh -c $HOME", Syntax::Expansion("$HOME".into())),
            ("sh -c 'echo ok' >out", Syntax::Operator(">out".into())),
            ("sh -c 'echo $1' x $HOME", Syntax::Expansion("$HOME".into())),
            ("bash run.sh $X", Syntax::Expansion("$X".into())),
            ("bash -x $X", Syntax::Expansion("$X".into())),
            (r#"sh -e "$X""#, Syntax::Expansion("$X".into())),
            (
                r#"env --chdir=/ sh -c "$X""#,
                Syntax::Expansion("$X".into()),
            ),
            (r#"nice -10 sh -c "$X""#, Syntax::Expansion("$X".into())),
            (r#"taskset -p 1 sh -c "$X""#, Syntax::Expansion("$X".into())),
            (r#"shell -c "$X""#, Syntax::Expansion("$X".into())),
        ] {
            assert_eq!(posix(command), Some(syntax), "{command:?}");
        }
        for (command, word) in [
            ("pwsh script.ps1 %PATH%", "%PATH%"),
            ("pwsh -File x.ps1 -c %PATH%", "%PATH%"),
            ("cmd echo %PATH%", "%PATH%"),
        ] {
            assert_eq!(
                cmd(command),
                Some(Syntax::Expansion(word.into())),
                "{command:?}"
            );
        }
    }

    /// cmd.exe builtins are recognized by their program name.
    #[test]
    fn recognizes_cmd_builtins() {
        for command in ["dir", "DIR /b", "type file.txt", "echo hi", "'mkdir' x"] {
            assert!(runs_cmd_builtin(command), "{:?}", command);
        }
        for command in ["", "git status", "where.exe dir", "directory"] {
            assert!(!runs_cmd_builtin(command), "{:?}", command);
        }
    }

    #[test]
    fn handles_empty_and_malformed_commands_without_panicking() {
        for (command, expected) in [
            ("", vec![]),
            ("\\\n", vec![]),
            ("\\", vec!["\\"]),
            (r"echo \", vec!["echo", r"\"]),
            ("echo 'unclosed &&", vec!["echo", "'unclosed &&"]),
            ("echo \"unclosed &&", vec!["echo", "\"unclosed &&"]),
            ("echo \"unclosed\\", vec!["echo", "\"unclosed\\"]),
        ] {
            assert_eq!(
                tokenize(command).collect::<Vec<_>>(),
                expected,
                "{command:?}"
            );
            assert_eq!(posix(command), None, "{command:?}");
            assert_eq!(cmd(command), None, "{command:?}");
        }
    }
}
