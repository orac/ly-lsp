//! The install layer: [`Command`] knowledge read out of the active LilyPond
//! installation's own `.ly` initialisation files.
//!
//! `\appoggiatura`, `\accent`, `\pp`, `\slurUp` and several hundred others are
//! defined in exactly the source [`command::scheme`](crate::command::scheme)
//! and [`document`](crate::document) already read for a user's own files —
//! the install files *are* `.ly` files, `foo = #(define-music-function …)`
//! and `foo = #(make-articulation 'foo)` alike. So this module adds no new
//! reading, only new files to point the readers at.
//!
//! It also builds the layer of markup command names, which come from the
//! installation's Scheme files instead: see [`load_markup_commands`].
//!
//! See "The install layer" in
//! [`doc/command-parsing.md`](../doc/command-parsing.md) for the fuller
//! design: why this particular file list and no others, and what remains —
//! predicate coverage and the note-analysis regression it risks are item 2
//! of that section's "Order of work", not built here.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use crate::command::Command;
use crate::command::variable::Variable;
use crate::context::{self, ContextType};
use crate::document;
use crate::note_names::NoteNames;
use crate::vocabulary::Layer;

/// The files LilyPond's own bootstrap (`ly/declarations-init.ly`, `\include`d
/// from `scm/lily/lily.scm`) pulls in, in that order — the definitions any
/// user file can reach without including anything itself.
///
/// `engraver-init.ly` and `performer-init.ly` appear in [`CONTEXT_FILES`] instead of
/// *this* list: they contain no top-level assignments at all, but are read for their context declarations.
const FILES: &[&str] = &[
    "declarations-init.ly",
    "music-functions-init.ly",
    "toc-init.ly",
    "drumpitch-init.ly",
    "chord-modifiers-init.ly",
    "script-init.ly",
    "chord-repetition-init.ly",
    "scale-definitions-init.ly",
    "dynamic-scripts-init.ly",
    "spanners-init.ly",
    "predefined-fretboards-init.ly",
    "string-tunings-init.ly",
    "property-init.ly",
    "grace-init.ly",
    "midi-init.ly",
    "paper-defaults-init.ly",
    "context-mods-init.ly",
];

/// The files [`load`] reads for [`ContextType`]s rather than commands:
/// `Staff`, `Voice`, `PianoStaff` and every other context type a score can
/// write `\new` or `\context` against.
///
/// LilyPond declares every context type *twice*. `engraver-init.ly` declares
/// it as an engraver context, `\description` and all; `performer-init.ly`
/// declares the same name again as a performer context, with everything
/// but the description repeated. [`load`] doesn't let the second occurrence
/// replace the first outright — that would discard every description, since
/// none of the performer copies carry one — it merges the two field by
/// field; see [`merge_context_type`].
const CONTEXT_FILES: &[&str] = &["engraver-init.ly", "performer-init.ly"];

/// The file names [`load`] reads for commands, in the order it reads them.
/// Exposed so a test can check every one exists in every installation the
/// tests find, without duplicating the list.
pub fn file_names() -> &'static [&'static str] {
    FILES
}

/// The file names [`load`] reads for context types, in the order it reads
/// them. The counterpart of [`file_names`] for [`CONTEXT_FILES`], for the
/// same reason: so a test can assert every one exists in every installation
/// without a second copy of the list to fall out of step.
pub fn context_file_names() -> &'static [&'static str] {
    CONTEXT_FILES
}

/// Builds the install [`Layer`] by reading [`FILES`] out of `share_dir`'s
/// `ly` directory, in
/// order, and folding every file's bindings into one map. A name bound more
/// than once — within a file, or by a later file in the list — keeps the
/// last binding, which is LilyPond's own resolution order: it parses these
/// files in this same sequence.
///
/// `share_dir` is the version-specific share directory
/// (`share/lilypond/2.24.3`) rather than the `ly` directory under it, because
/// the layer's third piece of knowledge — the note-name languages
/// [`NoteNames::read`] reads — lives in a sibling directory, `scm/lily`.
///
/// A file that can't be read (a version whose layout has shifted, a
/// permissions problem, `share_dir` not existing at all) is skipped rather than
/// failing the whole load: a smaller install layer beats none, and the
/// alternative is refusing every score undefined-reference diagnostics just
/// because one file went missing.
///
/// Built directly rather than through
/// [`definition::layer`](crate::command::definition::layer), which decorates
/// every command with the span of where its file wrote its name. That is
/// right for a layer belonging to one document, and wrong here: the span
/// would carry no file, so go-to-definition on `\appoggiatura` would offer a
/// range in whatever file the cursor happened to be in, wherever that was.
/// So [`Command::definition`] stays `None` for everything this builds —
/// `binding.command` where the reader found one, a bare
/// [`Variable`] where it found only a name — and
/// navigating into the install stays a "Later" item in the doc, waiting on a
/// decorator that carries a file alongside its span.
/// Also builds the [`ContextType`] namespace from [`CONTEXT_FILES`], merging
/// LilyPond's engraver and performer declarations of each type into one, and
/// binds every context type's name as a command too — a [`Variable`], since
/// `\context { \Staff … }` relies on `\Staff` being a real reference to the
/// `Staff` context definition, exactly as an ordinary zero-argument name
/// would be.
///
/// Carries the installation's note-name languages as well, so that a
/// [`Scope`](crate::vocabulary::Scope) built on this layer resolves pitches
/// and completes `\language` against the same version everything else here
/// came from.
pub fn load(share_dir: &Path) -> Layer {
    let ly_dir = &share_dir.join("ly");
    let mut commands: HashMap<String, Arc<dyn Command>> = HashMap::new();
    for file in FILES {
        let Ok(text) = std::fs::read_to_string(ly_dir.join(file)) else {
            continue;
        };
        for binding in document::parse_bindings(&text) {
            let command = binding.command.unwrap_or_else(|| {
                Arc::new(Variable::new(binding.name.clone())) as Arc<dyn Command>
            });
            commands.insert(binding.name, command);
        }
    }

    let mut context_types: HashMap<String, ContextType> = HashMap::new();
    for file in CONTEXT_FILES {
        let Ok(text) = std::fs::read_to_string(ly_dir.join(file)) else {
            continue;
        };
        let tree = document::parse(&text, None);
        for found in context::read(&tree, &text) {
            match context_types.remove(&found.name) {
                Some(engraver) => {
                    let name = found.name.clone();
                    context_types.insert(name, merge_context_type(engraver, found));
                }
                None => {
                    context_types.insert(found.name.clone(), found);
                }
            }
        }
    }

    // A context type's own name is a command too: `\Staff` substitutes the
    // `Staff` context definition, just as any other bare name does. A file's
    // own commands win where one happens to collide, on the same "nearer
    // binding wins" principle as everything else `insert`s into this map —
    // though no real name has been observed to collide.
    for name in context_types.keys() {
        commands
            .entry(name.clone())
            .or_insert_with(|| Arc::new(Variable::new(name.clone())) as Arc<dyn Command>);
    }

    Layer::new(origin(share_dir), commands)
        .with_context_types(context_types)
        .with_note_names(Arc::new(NoteNames::read(share_dir)))
}

/// The markup layer: the name of every markup command LilyPond defines in the
/// Scheme files it loads at startup, `\bold` and `\woodwind-diagram` alike.
///
/// Names only, each a bare [`Variable`], which is exactly what the words
/// layer knows of a markup command too. This layer exists because the words
/// file is generated, and its generator misses some: LilyPond 2.26.0 lists no
/// `\woodwind-diagram`, `\conditional-trill-markup`, `\compound-meter` or
/// `\customTabClef`, though every score can use them, so without this layer
/// each would be flagged as an undefined reference.
///
/// Kept apart from [`load`]'s layer, and below it, because markup commands
/// share their names with commands of other kinds: `\footnote` is a music
/// function in `music-functions-init.ly` as well as a markup command, and
/// `\override` and `\score` are reserved words as well. One namespace has room
/// for only one meaning per name, and a markup command's name with nothing
/// behind it says the least, so everything that knows more outranks it.
///
/// Which files are read comes from LilyPond itself, out of the lists in
/// `scm/lily/lily.scm` it loads them from (see [`scheme_file_names`]), so a
/// version that adds a file of markup commands is covered without a change
/// here. A file that can't be read is skipped, as in [`load`]; if `lily.scm`
/// itself can't be, the layer is empty and the words layer under it answers
/// alone, as it did before this layer existed.
pub fn load_markup_commands(share_dir: &Path) -> Layer {
    let scm_dir = share_dir.join("scm").join("lily");
    let mut commands: HashMap<String, Arc<dyn Command>> = HashMap::new();
    for file in scheme_file_names(share_dir) {
        let Ok(text) = std::fs::read_to_string(scm_dir.join(format!("{file}.scm"))) else {
            continue;
        };
        for name in markup_command_names(&text) {
            let command = Arc::new(Variable::new(name.clone())) as Arc<dyn Command>;
            commands.insert(name, command);
        }
    }
    Layer::new(origin(share_dir), commands)
}

/// The Scheme files, named without their `.scm`, that LilyPond loads into its
/// `(lily)` module at startup: the definitions any score can reach without a
/// `#(use-modules …)` of its own.
///
/// Read from the `init-scheme-files-…` lists in `scm/lily/lily.scm`, the
/// ones LilyPond's own startup loads them from. Empty if `lily.scm` can't be
/// read. Exposed so that a test can check every installation still lists its
/// files this way: if a version changes how, this finds nothing, and the
/// markup layer quietly goes empty.
pub fn scheme_file_names(share_dir: &Path) -> Vec<String> {
    let lily_scm = share_dir.join("scm").join("lily").join("lily.scm");
    std::fs::read_to_string(lily_scm)
        .map(|text| startup_scheme_files(&text))
        .unwrap_or_default()
}

/// The file names in every `(define init-scheme-files-… '( "…" … ))` of a
/// `lily.scm`. The lists hold nothing but strings, so each runs from its
/// `'(` to the next `)`.
fn startup_scheme_files(lily_scm: &str) -> Vec<String> {
    let code = strip_comments(lily_scm);
    let mut files = Vec::new();
    for (start, _) in code.match_indices("(define init-scheme-files-") {
        let rest = &code[start..];
        let Some(open) = rest.find("'(") else {
            continue;
        };
        let list = &rest[open + 2..];
        let list = &list[..list.find(')').unwrap_or(list.len())];
        // Between quotes, the odd-numbered pieces are the strings' contents.
        files.extend(list.split('"').skip(1).step_by(2).map(str::to_string));
    }
    files
}

/// `text` with every `;` comment blanked out, so that a parenthesis or a
/// quote inside a comment can't be mistaken for code.
///
/// Doesn't know about strings, so a `;` inside one would cut it short. The
/// one use, the file lists of `lily.scm`, has no `;` in any string.
fn strip_comments(text: &str) -> String {
    text.lines()
        .map(|line| line.split(';').next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The names of the markup commands, and markup list commands, a Scheme
/// file defines: `bold` for `(define-markup-command (bold layout props arg)`,
/// wherever it is written in code — at the top level, as most are, or nested,
/// as `\line` is inside an `(eval-when …)`.
///
/// A definition inside a comment or a string doesn't count, which leaves out
/// the examples LilyPond's files document the macros with: the
/// `(define-markup-command (mycommand …)` in a docstring of
/// `markup-macros.scm` defines nothing.
fn markup_command_names(scm: &str) -> Vec<String> {
    let code = code_only(scm);
    let mut names = Vec::new();
    for form in ["(define-markup-command", "(define-markup-list-command"] {
        for (at, _) in code.match_indices(form) {
            // Not `(define-markup-command-internal …`, and the name may be on
            // the next line.
            let Some(rest) = code[at + form.len()..].trim_start().strip_prefix('(') else {
                continue;
            };
            let end = rest
                .find(|c: char| c.is_whitespace() || c == ')')
                .unwrap_or(rest.len());
            let name = &rest[..end];
            if name.starts_with(|c: char| c.is_ascii_alphabetic()) {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// Scheme source with everything in its comments and strings blanked out,
/// line breaks kept, so that what is left to search is only code.
///
/// Knows the three things that can hide a `"` or a `;` from a naive search:
/// `;` comments, `#| … |#` block comments, and character literals such as
/// `#\"` and `#\;`.
fn code_only(scm: &str) -> String {
    enum State {
        Code,
        String,
        LineComment,
        BlockComment,
    }
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    let mut state = State::Code;
    let mut out = String::with_capacity(scm.len());
    let mut chars = scm.chars().peekable();
    while let Some(c) = chars.next() {
        match state {
            State::Code => match c {
                '"' => {
                    state = State::String;
                    out.push(' ');
                }
                ';' => {
                    state = State::LineComment;
                    out.push(' ');
                }
                '#' if chars.peek() == Some(&'|') => {
                    chars.next();
                    state = State::BlockComment;
                    out.push_str("  ");
                }
                '#' if chars.peek() == Some(&'\\') => {
                    chars.next();
                    let literal = chars.next().map_or(' ', blank);
                    out.push_str("  ");
                    out.push(literal);
                }
                _ => out.push(c),
            },
            State::String => match c {
                '\\' => {
                    out.push(' ');
                    out.push(chars.next().map_or(' ', blank));
                }
                '"' => {
                    state = State::Code;
                    out.push(' ');
                }
                _ => out.push(blank(c)),
            },
            State::LineComment => {
                if c == '\n' {
                    state = State::Code;
                }
                out.push(blank(c));
            }
            State::BlockComment => {
                if c == '|' && chars.peek() == Some(&'#') {
                    chars.next();
                    state = State::Code;
                    out.push_str("  ");
                } else {
                    out.push(blank(c));
                }
            }
        }
    }
    out
}

/// Folds `performer`'s declaration of a context type into `engraver`'s,
/// field by field, rather than letting one replace the other outright.
///
/// Named for which file each argument is expected to have come from, since
/// that's what motivates the asymmetry — `engraver-init.ly` carries the
/// `\description`, `performer-init.ly` never does — but the merge itself
/// doesn't assume it: whichever side actually has a description wins, and
/// aliases are the union of both, in `engraver`'s order with any new ones
/// `performer` adds appended. The name and both spans are `engraver`'s,
/// since only one of the two can be kept and there's no reason to prefer the
/// second file's over the first's.
fn merge_context_type(engraver: ContextType, performer: ContextType) -> ContextType {
    let mut aliases = engraver.aliases;
    for alias in performer.aliases {
        if !aliases.contains(&alias) {
            aliases.push(alias);
        }
    }
    ContextType {
        name: engraver.name,
        aliases,
        description: engraver.description.or(performer.description),
        name_span: engraver.name_span,
        block_span: engraver.block_span,
    }
}

/// The version an installation is of, read from the name of its
/// version-specific share directory: `share/lilypond/2.24.3` is `2.24.3`.
///
/// The same layout assumption [`load`] relies on to find [`FILES`] at all, and
/// the one the client makes in passing that directory as `lilypondShareDir`.
/// `None` for a directory not laid out that way, which is honest: we would
/// rather offer no version than a wrong one.
pub fn version(share_dir: &Path) -> Option<&str> {
    share_dir.file_name()?.to_str()
}

/// What hover calls this layer: `lilypond-2.24.3`, naming the version whose
/// files it read. A directory that doesn't name a [`version`] still names
/// LilyPond, just not which one.
fn origin(share_dir: &Path) -> String {
    match version(share_dir) {
        Some(version) => format!("lilypond-{version}"),
        None => "lilypond".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_directory_yields_an_empty_layer_rather_than_failing() {
        let layer = load(Path::new("/does/not/exist/ever"));
        assert!(layer.is_empty());
    }

    #[test]
    fn the_layer_is_named_for_the_version_it_read() {
        assert_eq!(
            origin(Path::new("/usr/share/lilypond/2.24.3")),
            "lilypond-2.24.3"
        );
    }

    /// A share directory holding just the `ly` files a test writes, so that
    /// [`load`] finds them where it expects them.
    fn share_dir_containing(dir: &Path) -> std::io::Result<std::path::PathBuf> {
        let ly_dir = dir.join("ly");
        std::fs::create_dir_all(&ly_dir)?;
        Ok(ly_dir)
    }

    #[test]
    fn reads_a_zero_argument_command_from_a_declared_file() {
        let dir = tempfile::tempdir().unwrap();
        let ly_dir = share_dir_containing(dir.path()).unwrap();
        std::fs::write(
            ly_dir.join("declarations-init.ly"),
            "break = #(make-music 'LineBreakEvent 'break-permission 'force)\n",
        )
        .unwrap();
        let layer = load(dir.path());
        let command = layer.get("break").expect("break");
        assert!(command.signature().is_empty());
        assert!(
            command.definition().is_none(),
            "install commands carry no span, on pain of navigating into the wrong file"
        );
    }

    #[test]
    fn reads_every_startup_file_list_in_lily_scm() {
        let lily_scm = r#"
;;  - Library definitions, need to be at the head of the list
(define init-scheme-files-lib
  '("color"
    "lily-library"))
;;  - Files containing definitions used later by other files later in load
(define init-scheme-files-used
  '("markup-macros"))
(define init-scheme-files-body
  '("define-markup-commands"

    "display-woodwind-diagrams"))

(define init-scheme-files
  (append init-scheme-files-lib
          init-scheme-files-used
          init-scheme-files-body))
"#;
        assert_eq!(
            startup_scheme_files(lily_scm),
            vec![
                "color",
                "lily-library",
                "markup-macros",
                "define-markup-commands",
                "display-woodwind-diagrams",
            ]
        );
    }

    #[test]
    fn reads_markup_and_markup_list_commands() {
        let scm = r#"
(define-markup-command (woodwind-diagram layout props instrument user-draw-commands)
  (symbol? list?)
  "Make a woodwind-instrument diagram."
  empty-stencil)

(define-markup-list-command (column-lines layout props args) (markup-list?)
  args)

(define-markup-command
  (conditional-trill-markup layout props force-rotation)
  (boolean?)
  empty-stencil)

(eval-when (expand load eval)
  (define-markup-command (line layout props args)
    (markup-list?)
    empty-stencil))
"#;
        let mut names = markup_command_names(scm);
        names.sort();
        assert_eq!(
            names,
            vec![
                "column-lines",
                "conditional-trill-markup",
                "line",
                "woodwind-diagram",
            ]
        );
    }

    #[test]
    fn markup_commands_in_comments_and_strings_are_not_read() {
        // The shapes `markup-macros.scm` and `define-markup-commands.scm`
        // document the macros with.
        let scm = r#"
(define (markup-function? x)
  "To add a markup command, use the define-markup-command utility.

  (define-markup-command (mycommand layout prop arg1 ...) (arg1-type? ...)
    \"my command usage and description\"
    ...function body...)
")
;;; (define-markup-command (command-name layout props args...)
#| (define-markup-command (in-a-block-comment layout props) () #f) |#
(defmacro-public define-markup-command (command-and-args . definition)
  "
(define-markup-command (@var{command} layout props @var{arg1})
"
  `(define-markup-command-internal ,command-and-args))
"#;
        assert_eq!(markup_command_names(scm), Vec::<String>::new());
    }

    #[test]
    fn a_quote_character_literal_does_not_start_a_string() {
        // Read as the start of a string, `#\"` would hide the definition
        // after it.
        let scm = r#"
(define quote-char #\")
(define-markup-command (after-the-literal layout props) () empty-stencil)
"#;
        assert_eq!(markup_command_names(scm), vec!["after-the-literal"]);
    }

    #[test]
    fn the_markup_layer_reads_the_files_lily_scm_names() {
        let dir = tempfile::tempdir().unwrap();
        let scm_dir = dir.path().join("scm").join("lily");
        std::fs::create_dir_all(&scm_dir).unwrap();
        std::fs::write(
            scm_dir.join("lily.scm"),
            "(define init-scheme-files-body\n  '(\"woodwind\"))\n",
        )
        .unwrap();
        std::fs::write(
            scm_dir.join("woodwind.scm"),
            "(define-markup-command (woodwind-diagram layout props i c) (symbol? list?) #f)\n",
        )
        .unwrap();
        std::fs::write(
            scm_dir.join("accreg.scm"),
            "(define-markup-command (set-symbol layout props name) (string?) #f)\n",
        )
        .unwrap();

        let layer = load_markup_commands(dir.path());
        assert!(layer.get("woodwind-diagram").is_some());
        assert!(
            layer.get("set-symbol").is_none(),
            "a file lily.scm doesn't load is one a score has to load itself"
        );
    }

    #[test]
    fn a_missing_lily_scm_yields_an_empty_markup_layer() {
        let layer = load_markup_commands(Path::new("/does/not/exist/ever"));
        assert!(layer.is_empty());
    }

    #[test]
    fn a_later_file_in_the_list_wins_over_an_earlier_one() {
        // Same shape as LilyPond's own parse order: later files are read
        // later, so a name both bind resolves to the later file's version.
        let dir = tempfile::tempdir().unwrap();
        let ly_dir = share_dir_containing(dir.path()).unwrap();
        std::fs::write(
            ly_dir.join("declarations-init.ly"),
            "dup = #(define-music-function (m) (ly:music?) m)\n",
        )
        .unwrap();
        std::fs::write(
            ly_dir.join("music-functions-init.ly"),
            "dup = #(define-music-function (a b) (ly:music? ly:music?) a)\n",
        )
        .unwrap();
        let layer = load(dir.path());
        assert_eq!(layer.get("dup").expect("dup").signature().len(), 2);
    }
}
