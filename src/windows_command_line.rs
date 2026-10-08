//! Windows command lines, which programs split into arguments themselves.
//!
//! Most programs use the rules of the Microsoft C runtime, which Rust's
//! standard library also implements. The parser here follows
//! `library/std/src/sys/args/windows.rs` of Rust (MIT or Apache-2.0, like
//! hyperfine), extended with the position of each word, and compiles on every
//! platform so that its users and tests do too.

use std::ops::Range;

/// A word of a command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// The byte range of the word in the command line, quotes included.
    pub span: Range<usize>,
    /// The word as the program sees it, without quotes and escapes.
    pub value: String,
}

/// How a program receives the arguments after its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Args {
    /// The rest of the command line as typed, or `None` if there is none.
    Raw(Option<String>),
    /// Arguments to quote for a batch file, which cmd.exe runs.
    Split(Vec<String>),
}

/// Split a command line into words as a Windows program does: the program
/// name, in which quotes only group and backslashes are literal, then the
/// arguments by the C runtime rules. Unlike the C runtime, which reads an
/// empty program name before leading spaces and tabs, skip them.
pub fn split(line: &str) -> Vec<Word> {
    match program(line) {
        Some((program, rest)) => std::iter::once(program)
            .chain(arguments(line, rest))
            .collect(),
        None => Vec::new(),
    }
}

/// Split text into arguments by the C runtime rules, as for the words after
/// the program name.
pub fn split_arguments(text: &str) -> Vec<Word> {
    arguments(text, 0)
}

/// Quote a value for display, if needed, so that the C runtime reads it back
/// as one argument.
pub fn quote(value: &str) -> String {
    if !value.is_empty() && !value.contains([' ', '\t', '"']) {
        return value.to_owned();
    }

    // Double the backslashes before a quote, which then needs one more.
    let mut quoted = String::from('"');
    let mut backslashes = 0;
    for character in value.chars() {
        match character {
            '\\' => backslashes += 1,
            '"' => {
                quoted.extend(std::iter::repeat_n('\\', backslashes + 1));
                backslashes = 0;
            }
            _ => backslashes = 0,
        }
        quoted.push(character);
    }
    quoted.extend(std::iter::repeat_n('\\', backslashes));
    quoted.push('"');
    quoted
}

/// Return the program of a command line and how to pass the rest to it, or
/// `None` if the line is blank. The rest goes to the program as typed, so
/// that it parses its arguments itself, as when started from cmd.exe.
///
/// Batch files get split arguments instead, which Rust's standard library
/// quotes for cmd.exe so that they arrive unchanged. This decision is
/// lexical, while the standard library decides by the resolved path: for
/// `C:\tools\x.cmd`, it first tries `C:\tools\x.cmd.exe`, which then gets
/// its arguments quoted by the C runtime rules instead of as typed.
pub fn invocation(line: &str) -> Option<(String, Args)> {
    let (program, rest) = program(line)?;

    // Windows ignores trailing dots and spaces in file names.
    let name = program
        .value
        .trim_end_matches(['.', ' '])
        .to_ascii_lowercase();
    let batch_file = name.ends_with(".bat") || name.ends_with(".cmd");

    let args = if batch_file {
        Args::Split(
            arguments(line, rest)
                .into_iter()
                .map(|word| word.value)
                .collect(),
        )
    } else {
        Args::Raw(
            Some(&line[rest..])
                .filter(|rest| !rest.is_empty())
                .map(str::to_owned),
        )
    };
    Some((program.value, args))
}

/// Read the program name of a command line, after any spaces and tabs, and
/// return it with the position of the rest of the line after the spaces and
/// tabs that follow it. Return `None` if the line is blank.
fn program(line: &str) -> Option<(Word, usize)> {
    let start = line.len() - line.trim_start_matches([' ', '\t']).len();
    if start == line.len() {
        return None;
    }

    // A quote only toggles whether spaces and tabs end the name.
    let mut value = String::new();
    let mut quoted = false;
    let mut end = line.len();
    for (index, character) in line[start..].char_indices() {
        match character {
            '"' => quoted = !quoted,
            ' ' | '\t' if !quoted => {
                end = start + index;
                break;
            }
            _ => value.push(character),
        }
    }

    let rest = line.len() - line[end..].trim_start_matches([' ', '\t']).len();
    Some((
        Word {
            span: start..end,
            value,
        },
        rest,
    ))
}

/// Split `line[start..]` into arguments by the C runtime rules, with spans
/// relative to `line`.
fn arguments(line: &str, start: usize) -> Vec<Word> {
    let mut words = Vec::new();
    let mut chars = line[start..]
        .char_indices()
        .map(|(index, character)| (start + index, character))
        .peekable();
    loop {
        // Skip the spaces and tabs before a word.
        while chars.next_if(|&(_, c)| c == ' ' || c == '\t').is_some() {}
        let Some(&(word_start, _)) = chars.peek() else {
            return words;
        };

        // Read the word up to the next space or tab outside quotes.
        let mut value = String::new();
        let mut quoted = false;
        let mut end = line.len();
        while let Some((index, character)) = chars.next() {
            match character {
                ' ' | '\t' if !quoted => {
                    end = index;
                    break;
                }
                // Backslashes are literal unless a quote follows: 2n of
                // them then become n, and 2n + 1 also escape the quote.
                '\\' => {
                    let mut backslashes = 1;
                    while chars.next_if(|&(_, c)| c == '\\').is_some() {
                        backslashes += 1;
                    }
                    if chars.peek().is_some_and(|&(_, c)| c == '"') {
                        value.extend(std::iter::repeat_n('\\', backslashes / 2));
                        if backslashes % 2 == 1 {
                            chars.next();
                            value.push('"');
                        }
                    } else {
                        value.extend(std::iter::repeat_n('\\', backslashes));
                    }
                }
                // Inside quotes, `""` is a literal quote.
                '"' if quoted => {
                    if chars.next_if(|&(_, c)| c == '"').is_some() {
                        value.push('"');
                    } else {
                        quoted = false;
                    }
                }
                '"' => quoted = true,
                _ => value.push(character),
            }
        }
        words.push(Word {
            span: word_start..end,
            value,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{invocation, quote, split, split_arguments, Args, Word};

    /// Split a command line and return the values of its words.
    fn values(line: &str) -> Vec<String> {
        split(line).into_iter().map(|word| word.value).collect()
    }

    /// Assert that a command line splits into the given words, like `chk` in
    /// the tests of Rust's standard library.
    fn chk(line: &str, expected: &[&str]) {
        assert_eq!(values(line), expected, "{line:?}");
    }

    /// A blank line has no words.
    #[test]
    fn empty() {
        chk("", &[]);
        chk(" \t ", &[]);
    }

    /// Single words, also outside ASCII.
    #[test]
    fn single_words() {
        chk("EXE one_word", &["EXE", "one_word"]);
        chk("EXE a", &["EXE", "a"]);
        chk("EXE 😅", &["EXE", "😅"]);
        chk("EXE 😅🤦", &["EXE", "😅🤦"]);
    }

    /// The examples of Microsoft's documentation of the C runtime.
    #[test]
    fn official_examples() {
        chk(r#"EXE "abc" d e"#, &["EXE", "abc", "d", "e"]);
        chk(r#"EXE a\\\b d"e f"g h"#, &["EXE", r"a\\\b", "de fg", "h"]);
        chk(r#"EXE a\\\"b c d"#, &["EXE", r#"a\"b"#, "c", "d"]);
        chk(r#"EXE a\\\\"b c" d e"#, &["EXE", r"a\\b c", "d", "e"]);
    }

    /// Unlike in the C runtime, leading whitespace doesn't make an empty
    /// program name.
    #[test]
    fn whitespace_behavior() {
        chk(" test", &["test"]);
        chk("  test", &["test"]);
        chk(" test test2", &["test", "test2"]);
        chk(" test  test2", &["test", "test2"]);
        chk("test test2 ", &["test", "test2"]);
        chk("test  test2 ", &["test", "test2"]);
        chk("test ", &["test"]);
        chk("test\ttest2\n", &["test", "test2\n"]);
    }

    /// Doubled quotes, and quotes in the program name, which only group.
    #[test]
    fn genius_quotes() {
        chk(r#"EXE "" """#, &["EXE", "", ""]);
        chk(r#"EXE "" """"#, &["EXE", "", r#"""#]);
        chk(
            r#"EXE "this is """all""" in the same argument""#,
            &["EXE", r#"this is "all" in the same argument"#],
        );
        chk(r#"EXE "a"""#, &["EXE", r#"a""#]);
        chk(r#"EXE "a"" a"#, &["EXE", r#"a" a"#]);
        // quotes cannot be escaped in command names
        chk(r#""EXE" check"#, &["EXE", "check"]);
        chk(r#""EXE check""#, &["EXE check"]);
        chk(r#""EXE """for""" check"#, &["EXE for check"]);
        chk(r#""EXE \"for\" check"#, &[r"EXE \for\ check"]);
        chk(
            r#""EXE \" for \" check"#,
            &[r"EXE \", "for", r#"""#, "check"],
        );
        chk(r#"E"X"E test"#, &["EXE", "test"]);
        chk(r#"EX""E test"#, &["EXE", "test"]);
    }

    /// The rules of the C runtime since 2008, from
    /// <https://daviddeley.com/autohotkey/parameters/parameters.htm#WINCRULESEX>.
    #[test]
    fn post_2008() {
        chk("EXE CallMeIshmael", &["EXE", "CallMeIshmael"]);
        chk(r#"EXE "Call Me Ishmael""#, &["EXE", "Call Me Ishmael"]);
        chk(r#"EXE Cal"l Me I"shmael"#, &["EXE", "Call Me Ishmael"]);
        chk(r#"EXE CallMe\"Ishmael"#, &["EXE", r#"CallMe"Ishmael"#]);
        chk(r#"EXE "CallMe\"Ishmael""#, &["EXE", r#"CallMe"Ishmael"#]);
        chk(r#"EXE "Call Me Ishmael\\""#, &["EXE", r"Call Me Ishmael\"]);
        chk(r#"EXE "CallMe\\\"Ishmael""#, &["EXE", r#"CallMe\"Ishmael"#]);
        chk(r#"EXE a\\\b"#, &["EXE", r"a\\\b"]);
        chk(r#"EXE "a\\\b""#, &["EXE", r"a\\\b"]);
        chk(
            r#"EXE "\"Call Me Ishmael\"""#,
            &["EXE", r#""Call Me Ishmael""#],
        );
        chk(r#"EXE "C:\TEST A\\""#, &["EXE", r"C:\TEST A\"]);
        chk(r#"EXE "\"C:\TEST A\\\"""#, &["EXE", r#""C:\TEST A\""#]);
        chk(r#"EXE "a b c"  d  e"#, &["EXE", "a b c", "d", "e"]);
        chk(r#"EXE "ab\"c"  "\\"  d"#, &["EXE", r#"ab"c"#, r"\", "d"]);
        chk(r#"EXE a\\\b d"e f"g h"#, &["EXE", r"a\\\b", "de fg", "h"]);
        chk(r#"EXE a\\\"b c d"#, &["EXE", r#"a\"b"#, "c", "d"]);
        chk(r#"EXE a\\\\"b c" d e"#, &["EXE", r"a\\b c", "d", "e"]);
        // Double Double Quotes
        chk(r#"EXE "a b c"""#, &["EXE", r#"a b c""#]);
        chk(
            r#"EXE """CallMeIshmael"""  b  c"#,
            &["EXE", r#""CallMeIshmael""#, "b", "c"],
        );
        chk(
            r#"EXE """Call Me Ishmael""""#,
            &["EXE", r#""Call Me Ishmael""#],
        );
        chk(
            r#"EXE """"Call Me Ishmael"" b c"#,
            &["EXE", r#""Call"#, "Me", "Ishmael", "b", "c"],
        );
    }

    /// Characters that POSIX shells treat specially are literal.
    #[test]
    fn keeps_posix_syntax_literally() {
        chk(
            r"findstr /L fonts C:\Windows\win.ini",
            &["findstr", "/L", "fonts", r"C:\Windows\win.ini"],
        );
        chk("echo 'a b' #c $d", &["echo", "'a", "b'", "#c", "$d"]);
    }

    /// An unclosed quote extends to the end of the line.
    #[test]
    fn unclosed_quotes() {
        chk(r#"EXE "a b"#, &["EXE", "a b"]);
        chk(r#"EXE "a\"#, &["EXE", r"a\"]);
        chk(r#""C:\Program Files\x"#, &[r"C:\Program Files\x"]);
    }

    /// Spans cover each word with its quotes, in bytes.
    #[test]
    fn spans_cover_words_with_quotes() {
        let line = r#"  "C:\a b\x.exe"	 é"f g" ""  h  "#;
        let words = split(line);
        assert_eq!(
            words,
            [
                Word {
                    span: 2..16,
                    value: r"C:\a b\x.exe".into()
                },
                Word {
                    span: 18..25,
                    value: "éf g".into()
                },
                Word {
                    span: 26..28,
                    value: "".into()
                },
                Word {
                    span: 30..31,
                    value: "h".into()
                },
            ]
        );
        assert_eq!(&line[words[1].span.clone()], r#"é"f g""#);
        assert_eq!(split_arguments(" a  b")[1].span, 4..5);
    }

    /// Quoting for display reads back as the same single argument.
    #[test]
    fn quote_round_trips() {
        for (value, quoted) in [
            ("plain", "plain"),
            ("", r#""""#),
            ("a b", r#""a b""#),
            ("a\tb", "\"a\tb\""),
            (r"C:\x\", r"C:\x\"),
            (r"C:\x y\", r#""C:\x y\\""#),
            (r#"a "b" c"#, r#""a \"b\" c""#),
            (r#"a\"b"#, r#""a\\\"b""#),
            ("'single'", "'single'"),
        ] {
            assert_eq!(quote(value), quoted, "{value:?}");
            let words = split_arguments(&quote(value));
            assert_eq!(words.len(), 1, "{value:?}");
            assert_eq!(words[0].value, value);
        }
    }

    /// The rest of the line goes to a program as typed.
    #[test]
    fn invocation_passes_the_rest_as_typed() {
        assert_eq!(invocation(""), None);
        assert_eq!(invocation("  \t"), None);
        assert_eq!(
            invocation(r#"  "C:\a b\x.exe"  'a   b'  C:\x\ "q \"r\" s" "#),
            Some((
                r"C:\a b\x.exe".to_owned(),
                Args::Raw(Some(r#"'a   b'  C:\x\ "q \"r\" s" "#.to_owned()))
            ))
        );
        assert_eq!(
            invocation("prog  "),
            Some(("prog".to_owned(), Args::Raw(None)))
        );
        // Only the file name's extension counts.
        assert_eq!(
            invocation(r"C:\x.cmd\prog a&b"),
            Some((
                r"C:\x.cmd\prog".to_owned(),
                Args::Raw(Some("a&b".to_owned()))
            ))
        );
    }

    /// Batch files get split arguments, also with trailing dots or spaces.
    #[test]
    fn invocation_splits_arguments_for_batch_files() {
        for program in ["x.bat", "X.CMD", r"C:\a\x.bat.", r#""C:\a b\x.Cmd . ""#] {
            let (_, args) = invocation(&format!(r#"{program} "a&b" c\"#)).unwrap();
            assert_eq!(
                args,
                Args::Split(vec!["a&b".into(), r"c\".into()]),
                "{program:?}"
            );
        }
        assert_eq!(invocation("x.bat").unwrap().1, Args::Split(Vec::new()));
    }

    /// The lexical batch file check misses that the standard library runs
    /// `C:\tools\x.cmd.exe` for `C:\tools\x.cmd` if it exists. That program
    /// then gets arguments quoted by the C runtime rules instead of as typed.
    #[test]
    fn invocation_assumes_a_batch_file_by_its_name() {
        assert_eq!(
            invocation(r"C:\tools\x.cmd 'a   b'").unwrap().1,
            Args::Split(vec!["'a".into(), "b'".into()])
        );
    }
}
