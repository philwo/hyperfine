//! Conservative detection of shell syntax in commands run without a shell.

use std::iter::Peekable;
use std::ops::Range;
use std::str::CharIndices;

use crate::windows_command_line;

/// Detects the variable assignment at the start of a command like
/// `OMP_NUM_THREADS=8 my_command`.
pub fn starts_with_assignment(command: &str) -> bool {
    starts_with_assignment_in(command, Flavor::platform())
}

/// Detect a leading assignment as [`starts_with_assignment`] does, with the
/// words of the given shell flavor. The word counts as typed, so that a
/// quoted name such as `"A"=1` is no assignment.
fn starts_with_assignment_in(command: &str, flavor: Flavor) -> bool {
    match flavor {
        Flavor::Posix => tokenize(command).next().is_some_and(is_assignment),
        Flavor::Cmd => windows_command_line::split(command)
            .first()
            .is_some_and(|word| is_assignment(&command[word.span.clone()])),
    }
}

/// Whether a word is a variable assignment like `NAME=value`.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

/// Shell syntax that a command run without a shell passes on literally. Each
/// variant holds the word that contains it, without quotes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Syntax {
    /// An operator such as `&&`, `|`, `;`, `&`, or a redirection, standalone
    /// (`>`) or attached to a word (`>/dev/null`, `2>&1`). On Windows also a
    /// line feed, and a caret that escapes an operator, a parenthesis, a
    /// caret, or a quote for cmd.exe.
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

/// The syntax that `-S` would interpret on this platform, which also decides
/// how a command splits into words without a shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flavor {
    /// `sh`, which expands `$` and backticks, globs, and braces. Commands
    /// split with shell-like quoting.
    Posix,
    /// cmd.exe, which expands `%NAME%` and leaves patterns to programs.
    /// Commands split like Windows command lines.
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
    // Split the command into words and find the strongest syntax in each.
    let (words, kinds): (Vec<String>, Vec<Option<Kind>>) = match flavor {
        Flavor::Posix => tokenize(command)
            .map(|token| (unquote(token), scan_posix(token)))
            .unzip(),
        Flavor::Cmd => scan_cmd(command, is_defined),
    };

    // Report it in the words that no explicitly invoked shell interprets.
    let interpreted = shell_interpreted(&words, flavor);
    words
        .into_iter()
        .zip(kinds)
        .enumerate()
        .filter(|(index, _)| !interpreted.contains(index))
        .filter_map(|(_, (word, kind))| {
            Some(match kind? {
                Kind::Operator => Syntax::Operator(word),
                Kind::Expansion => Syntax::Expansion(word),
                Kind::Pattern => Syntax::Pattern(word),
            })
        })
        .collect()
}

/// Whether a command's program is a cmd.exe builtin such as `dir`, which only
/// runs with `-S`. Always false on Unix, where `-S` selects sh.
pub fn runs_cmd_builtin(command: &str) -> bool {
    runs_cmd_builtin_in(command, Flavor::platform())
}

/// Detect a builtin as [`runs_cmd_builtin`] does, for the given shell flavor.
/// The program counts as typed, because cmd.exe doesn't recognize a quoted
/// builtin such as `"ver"`.
fn runs_cmd_builtin_in(command: &str, flavor: Flavor) -> bool {
    const BUILTINS: &[&str] = &[
        "assoc", "break", "call", "cd", "chdir", "cls", "color", "copy", "date", "del", "dir",
        "echo", "endlocal", "erase", "exit", "for", "ftype", "goto", "if", "md", "mkdir", "mklink",
        "move", "path", "pause", "popd", "prompt", "pushd", "rd", "rem", "ren", "rename", "rmdir",
        "set", "setlocal", "shift", "start", "time", "title", "type", "ver", "verify", "vol",
    ];
    flavor == Flavor::Cmd
        && windows_command_line::split(command)
            .first()
            .is_some_and(|word| {
                BUILTINS.contains(&program_name(&command[word.span.clone()]).as_str())
            })
}

/// The kinds of syntax, from strongest to weakest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Operator,
    Expansion,
    Pattern,
}

/// Return the strongest kind of sh syntax in a token that is neither quoted
/// nor escaped, ignoring the quotes that keep it literal.
fn scan_posix(token: &str) -> Option<Kind> {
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
            (_, '\\') => index += 1,
            (Some('"'), '"') => quote = None,
            (None, '\'' | '"') => quote = Some(character),
            (None, '>' | '<' | '|' | ';' | '&') => return Some(Kind::Operator),
            (_, '$') => {
                if next
                    .is_some_and(|next| next.is_ascii_alphanumeric() || "_{(@*#?$!".contains(next))
                {
                    found_kind(Kind::Expansion);
                }
            }
            (_, '`') => found_kind(Kind::Expansion),
            (None, '*' | '?') => found_kind(Kind::Pattern),
            (None, '~') if index == 0 => found_kind(Kind::Pattern),
            (None, '[') => bracket = true,
            (None, ']') if bracket => found_kind(Kind::Pattern),
            (None, '{') => brace = true,
            (None, ',') if brace => brace_list = true,
            (None, '.') if brace && next == Some('.') => brace_list = true,
            (None, '}') if brace_list => found_kind(Kind::Pattern),
            _ => {}
        }
        index += 1;
    }
    found
}

/// Split a command line into the words that a Windows program reads, and
/// return each with the strongest kind of syntax that cmd.exe would interpret
/// in it. cmd.exe reads the whole line before the program splits it, and its
/// quotes differ from the C runtime's, so the line is scanned as a whole and
/// each finding goes to the word that contains it. That cmd.exe's /C removes
/// the first and the last quote of some lines isn't modeled.
fn scan_cmd(command: &str, is_defined: &dyn Fn(&str) -> bool) -> (Vec<String>, Vec<Option<Kind>>) {
    let words = windows_command_line::split(command);
    let mut kinds: Vec<Option<Kind>> = vec![None; words.len()];
    let mut found = |position: usize, kind: Kind| {
        if let Some(index) = words.iter().position(|word| word.span.contains(&position)) {
            kinds[index] = Some(kinds[index].map_or(kind, |found| found.min(kind)));
        }
    };

    // Expansions come first, regardless of quotes and carets. After an
    // undefined %NAME%, cmd.exe continues at its second `%`.
    let mut index = 0;
    while let Some(offset) = command[index..].find('%') {
        let position = index + offset;
        index = position + 1;
        if let Some(length) = cmd_expansion(&command[position..], is_defined) {
            found(position, Kind::Expansion);
            index = position + length;
        }
    }

    // Then operators outside quotes. A quote always toggles quoting, even
    // after a backslash.
    let mut quoted = false;
    let mut chars = command.char_indices().peekable();
    while let Some((position, character)) = chars.next() {
        match character {
            // /C ends the command at a line feed, even in quotes.
            '\n' => found(position, Kind::Operator),
            '"' => quoted = !quoted,
            _ if quoted => {}
            '&' | '|' | '<' | '>' => found(position, Kind::Operator),
            // Without a shell, a caret reaches the program. One before
            // another character, as in `HEAD^`, is more likely meant for it.
            '^' if chars
                .next_if(|&(_, next)| "&|<>()^\"".contains(next))
                .is_some() =>
            {
                found(position, Kind::Operator)
            }
            _ => {}
        }
    }

    let values = words.into_iter().map(|word| word.value).collect();
    (values, kinds)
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

/// Return the length in bytes of the expansion that cmd.exe performs for
/// `text`, which starts with `%`: `%NAME%`, or `%NAME:~a,b%` and `%NAME:x=y%`
/// with a modifier. Unlike sh, cmd.exe keeps the text as typed if NAME is
/// undefined, so `date +%H%M` runs the same with and without cmd.exe.
fn cmd_expansion(text: &str, is_defined: &dyn Fn(&str) -> bool) -> Option<usize> {
    let end = text[1..].find('%')? + 1;
    let name = text[1..end].split(':').next().unwrap_or_default();
    let defined = !name.is_empty()
        && (CMD_DYNAMIC_VARIABLES
            .iter()
            .any(|variable| variable.eq_ignore_ascii_case(name))
            || is_defined(name));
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
///
/// On Windows, a POSIX shell such as MSYS2's bash gets the rest of the line
/// as typed and splits it by its own rules, so everything from the command
/// string on counts, also redirections after it.
fn shell_interpreted(words: &[String], flavor: Flavor) -> Range<usize> {
    let Some(program) = skip_wrappers(words) else {
        return 0..0;
    };
    let options = program + 1;
    match program_name(&words[program]).as_str() {
        "sh" | "bash" | "dash" | "zsh" | "ksh" | "fish" => {
            match (posix_command_string(words, options), flavor) {
                (Some(index), Flavor::Posix) => index..index + 1,
                (Some(index), Flavor::Cmd) => index..words.len(),
                (None, _) => 0..0,
            }
        }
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
                } else if is_assignment(word) {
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

/// Return the index of a POSIX shell's command string: the first argument
/// after the options, if they include `-c`. Later words become `$0` and the
/// positional parameters, which the shell doesn't parse.
fn posix_command_string(words: &[String], mut index: usize) -> Option<usize> {
    let mut command = false;
    while let Some(word) = words.get(index) {
        if word == "--" || word == "-" {
            index += 1;
            break;
        } else if word == "--command" {
            command = true;
        } else if word.starts_with("--command=") {
            return Some(index);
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
    (command && index < words.len()).then_some(index)
}

/// Return the index range that PowerShell runs as a command: everything after
/// `-Command`, or after the options for Windows PowerShell, which treats
/// positional arguments as a command while pwsh treats them as a script.
fn powershell_command(
    words: &[String],
    mut index: usize,
    positional_command: bool,
) -> Range<usize> {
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
    use super::{
        find_in, runs_cmd_builtin_in, starts_with_assignment_in, tokenize, Flavor, Syntax,
    };

    /// Leading assignments in sh syntax, as typed.
    #[test]
    fn detects_leading_assignments() {
        let posix = |command| starts_with_assignment_in(command, Flavor::Posix);
        assert!(posix("A=1 command"));
        assert!(posix("A=$HOME command"));
        assert!(posix("A= command"));
        assert!(posix("_A2='hello world' B=2 command"));
        assert!(posix("A=1"));
        assert!(posix(" # comment\n A=1 command"));

        assert!(!posix(""));
        assert!(!posix("# A=1 command"));
        assert!(!posix("command A=1"));
        assert!(!posix("env A=1 command"));
        assert!(!posix("'A=1' command"));
        assert!(!posix("\"A\"=1 command"));
        assert!(!posix(r"A\=1 command"));
        assert!(!posix("./A=1 command"));
        assert!(!posix("1A=1 command"));
        assert!(!posix("A-B=1 command"));
        assert!(!posix("=1 command"));
        assert!(!posix("A"));
    }

    /// Leading assignments in Windows words, as typed.
    #[test]
    fn detects_leading_assignments_in_windows_words() {
        let cmd = |command| starts_with_assignment_in(command, Flavor::Cmd);
        assert!(cmd("A=1 command"));
        assert!(cmd(r"  INCLUDE=C:\inc command"));
        assert!(cmd(r#"A="x y" command"#));

        assert!(!cmd(""));
        assert!(!cmd("command A=1"));
        assert!(!cmd("\"A\"=1 command"));
        assert!(!cmd("\"A=1\" command"));
        assert!(!cmd(r"C:\A=1 command"));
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

    /// cmd.exe's operators are `&`, `|`, `<`, and `>`, not `;`, and its /C
    /// ends at a line feed.
    #[test]
    fn finds_cmd_operators() {
        for operator in ["&&", "||", "|", ">", ">>", "<", "&"] {
            let command = format!("echo café\t{operator} 日本語");
            assert_eq!(cmd(&command), Some(Syntax::Operator(operator.into())));
        }
        for (command, word) in [
            ("echo hi >NUL", ">NUL"),
            ("make 2>&1", "2>&1"),
            ("a|b", "a|b"),
            ("echo hello>out", "hello>out"),
            (r"type C:\in.txt>C:\out.txt", r"C:\in.txt>C:\out.txt"),
            ("echo a\nnext", "a\nnext"),
            ("echo \"a\nb\"", "a\nb"),
            (r#"echo "&&" || next"#, "||"),
        ] {
            assert_eq!(
                cmd(command),
                Some(Syntax::Operator(word.into())),
                "{command:?}"
            );
        }
        for command in ["echo a;b", "echo a ; b", "echo a,b=c"] {
            assert_eq!(cmd(command), None, "{command:?}");
        }
    }

    /// A caret escapes the next character for cmd.exe but reaches the program
    /// without a shell. Only carets before characters that cmd.exe would
    /// interpret otherwise count, so `HEAD^` passes.
    #[test]
    fn finds_carets_that_escape_cmd_syntax() {
        for (command, word) in [
            ("echo x^&y", "x^&y"),
            ("echo a ^| b", "^|"),
            ("echo ^> ^<", "^>"),
            ("echo ^(x^)", "^(x^)"),
            ("echo ^^", "^^"),
            ("git log HEAD^^", "HEAD^^"),
            ("echo ^\"a b^\"", "^a b^"),
            // An escaped caret leaves the operator after it unescaped.
            ("echo ^^&", "^^&"),
        ] {
            assert_eq!(
                cmd(command),
                Some(Syntax::Operator(word.into())),
                "{command:?}"
            );
        }
        for command in [
            "git rev-parse HEAD^",
            "git log HEAD^1 HEAD^{tree}",
            "echo a^b",
            r#"echo "x ^& y""#,
        ] {
            assert_eq!(cmd(command), None, "{command:?}");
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
            (r"type C:\%NAME%\win.ini", r"C:\%NAME%\win.ini"),
            // Neither single quotes nor carets keep cmd.exe from expanding.
            ("echo '%PATH%'", "'%PATH%'"),
            ("echo ^%PATH%", "^%PATH%"),
            ("echo %OS:~0,3%", "%OS:~0,3%"),
            ("echo %OS:Win=Lin%", "%OS:Win=Lin%"),
            // Dynamic variables that cmd.exe computes itself.
            ("echo %cd%", "%cd%"),
            ("echo %RANDOM%", "%RANDOM%"),
            // An undefined %h% stays, and cmd.exe continues at its second `%`.
            ("echo %h%OS%", "%h%OS%"),
            ("echo %%OS%%", "%%OS%%"),
            ("echo 100% %PATH%", "%PATH%"),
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
            "echo %PATH",
            "echo $HOME `date`",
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
        assert_eq!(cmd("echo %OS%>o"), Some(Syntax::Operator("%OS%>o".into())));
    }

    /// Quoted and escaped syntax is passed on literally, as intended.
    #[test]
    fn ignores_quoted_and_escaped_syntax() {
        for command in [
            "echo '$HOME'",
            r"echo \$HOME",
            r#"echo "\$HOME""#,
            r#"echo "a>b" "a|b""#,
            r#"echo "&&""#,
            r#"python -c "print(1 > 0)""#,
            "echo foo#bar",
            "echo NAME=value",
        ] {
            assert_eq!(posix(command), None, "{command:?}");
            assert_eq!(cmd(command), None, "{command:?}");
        }

        // Single quotes, backslashes, and `#` mean nothing to cmd.exe.
        for (command, word) in [
            ("echo 'a>b'", "'a>b'"),
            (r"echo a\>b", r"a\>b"),
            ("echo '&&'", "'&&'"),
            (r"echo \&\&", r"\&\&"),
            (r#"echo '&'"&""#, "'&'&"),
            ("echo # && ignored", "&&"),
        ] {
            assert_eq!(posix(command), None, "{command:?}");
            assert_eq!(
                cmd(command),
                Some(Syntax::Operator(word.into())),
                "{command:?}"
            );
        }
    }

    /// A backslash escapes a quote for the C runtime but not for cmd.exe, so
    /// the operator after it belongs to a quoted word.
    #[test]
    fn follows_cmd_quotes_across_words() {
        let command = r#"echo "escaped \" && still quoted""#;
        assert_eq!(posix(command), None);
        assert_eq!(
            cmd(command),
            Some(Syntax::Operator(r#"escaped " && still quoted"#.into()))
        );
        assert_eq!(cmd(r#"echo "a\" b" c"#), None);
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
            r"C:\Windows\System32\cmd.exe /c dir > nul",
            r#""C:\Windows\System32\cmd.exe" /d /c echo a & echo b"#,
            "cmd /k echo a & echo b",
            "pwsh -Command Get-ChildItem | Select-Object -First 1",
            "pwsh -NoProfile -c echo %PATH% > NUL",
            "powershell -ExecutionPolicy Bypass -command echo a; echo b",
            "powershell Get-Date | Out-Null",
            // The shell's runtime splits the rest of the line, so all of it
            // counts as the command string.
            "bash -c 'echo a | cat'",
            r#""C:\Program Files\Git\bin\bash.exe" --norc -c "a && b" > out"#,
            r"env A=1 C:\msys64\usr\bin\sh.exe -c 'a & b'",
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
            ("bash run.sh %PATH%", "%PATH%"),
            (r"C:\tools\shell.exe -c %PATH%", "%PATH%"),
        ] {
            assert_eq!(
                cmd(command),
                Some(Syntax::Expansion(word.into())),
                "{command:?}"
            );
        }
    }

    /// cmd.exe builtins are recognized by their program name as typed, and
    /// only for cmd.exe.
    #[test]
    fn recognizes_cmd_builtins() {
        for command in ["dir", "DIR /b", "type file.txt", "echo hi", " mkdir x"] {
            assert!(runs_cmd_builtin_in(command, Flavor::Cmd), "{:?}", command);
            assert!(
                !runs_cmd_builtin_in(command, Flavor::Posix),
                "{:?}",
                command
            );
        }
        for command in [
            "",
            "git status",
            "where.exe dir",
            "directory",
            "\"mkdir\" x",
            "'mkdir' x",
        ] {
            assert!(!runs_cmd_builtin_in(command, Flavor::Cmd), "{:?}", command);
        }
    }

    /// Malformed commands split without errors or panics.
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
        }

        for command in [
            "",
            "\\",
            r"echo \",
            "echo \"unclosed &&",
            "echo \"a\" \"b &&",
            "echo %",
            "^",
            "x ^",
        ] {
            assert_eq!(cmd(command), None, "{command:?}");
        }
        for (command, word) in [("\\\n", "\\\n"), ("echo 'unclosed &&", "&&")] {
            assert_eq!(
                cmd(command),
                Some(Syntax::Operator(word.into())),
                "{command:?}"
            );
        }
    }
}
