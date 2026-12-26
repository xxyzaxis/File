use std::path::Path;
use std::sync::OnceLock;

use syntect::parsing::{SyntaxDefinition, SyntaxReference, SyntaxSet, SyntaxSetBuilder};

const SAME_AS: &[(&str, &str)] = &[
	("mjs", "js"), ("cjs", "js"), ("jsonc", "json"), ("json5", "js"), ("ipynb", "json"), ("webmanifest", "json"),
	("csproj", "xml"), ("vbproj", "xml"), ("vcxproj", "xml"), ("fsproj", "xml"), ("props", "xml"), ("targets", "xml"), ("xaml", "xml"),
	("plist", "xml"), ("resx", "xml"), ("nuspec", "xml"), ("vue", "html"), ("svelte", "html"),
];

#[derive(Clone, Copy, PartialEq)]
enum Family {
	C,
	Script,
	Css,
	Hash,
	PowerShell,
	Ini,
	Basic,
}

const OWN: &[(&str, &str, Family, &str)] = &[
	("TypeScript", "ts tsx mts cts jsx", Family::Script, "abstract any as asserts async await bigint boolean break case catch class const constructor continue debugger declare default delete do else enum export extends finally for from function get if implements import in infer instanceof interface is keyof let namespace never new number object of override private protected public readonly return satisfies set static string super switch symbol this throw try type typeof unique unknown var void while with yield"),
	("Kotlin", "kt kts", Family::C, "abstract actual annotation as break by catch class companion const constructor continue data do else enum expect external final finally for fun get if import in infix init inline inner interface internal is lateinit object open operator out override package private protected public reified return sealed set super suspend tailrec this throw try typealias val var vararg when where while"),
	("Swift", "swift", Family::C, "actor any as associatedtype async await break case catch class continue convenience default defer deinit do else enum extension fallthrough fileprivate final for func get guard if import in indirect init inout internal is lazy let mutating nonisolated open operator override private protocol public repeat required rethrows return self set some static struct subscript super switch throw throws try typealias unowned var weak where while"),
	("Dart", "dart", Family::C, "abstract as assert async await base break case catch class const continue covariant default deferred do dynamic else enum export extends extension external factory final finally for get if implements import in interface is late library mixin new on operator part required rethrow return sealed set show static super switch sync this throw try typedef var void when while with yield"),
	("Zig", "zig", Family::C, "align allowzero and anyframe anytype asm async await break callconv catch comptime const continue defer else enum errdefer error export extern fn for if inline noalias nosuspend opaque or orelse packed pub resume return struct suspend switch test threadlocal try union unreachable usingnamespace var volatile while"),
	("Shader", "hlsl glsl wgsl vert frag comp fx fxh", Family::C, "attribute bool break buffer case cbuffer const continue default discard do else false float float2 float3 float4 float4x4 fn for half highp if in inout int layout let lowp mat2 mat3 mat4 mediump out precision register return sampler sampler2D shared static struct switch uint uniform var varying vec2 vec3 vec4 void while"),
	("CSS with nesting", "scss less", Family::Css, "important default and or not from through to if else"),
	("TOML", "toml lock", Family::Ini, ""),
	("INI", "ini cfg conf inf reg editorconfig gitconfig env", Family::Ini, ""),
	("PowerShell", "ps1 psm1 psd1", Family::PowerShell, "begin break catch class continue data do dynamicparam else elseif end enum exit filter finally for foreach from function hidden if in param process return static switch throw trap try until using while"),
	("CMake", "cmake", Family::Hash, "AND CACHE COMMAND DEFINED ELSE ELSEIF ENDFOREACH ENDFUNCTION ENDIF ENDMACRO EQUAL EXISTS FOREACH FUNCTION IF INTERFACE MACRO MATCHES NOT OR PRIVATE PUBLIC REQUIRED STREQUAL VERSION else elseif endforeach endfunction endif endmacro foreach function if macro while"),
	("Dockerfile", "dockerfile", Family::Hash, "ADD ARG AS CMD COPY ENTRYPOINT ENV EXPOSE FROM HEALTHCHECK LABEL ONBUILD RUN SHELL STOPSIGNAL USER VOLUME WORKDIR"),
	("Nim", "nim", Family::Hash, "and as asm block break case cast concept const continue converter defer discard distinct div do elif else end enum except export finally for from func if import in include interface is isnot iterator let macro method mixin mod nil not notin object of or out proc ptr raise ref return shl shr static template try tuple type using var when while xor yield"),
	("Elixir", "ex exs", Family::Hash, "after alias and case catch cond def defdelegate defguard defimpl defmacro defmodule defp defprotocol defstruct do else end fn for if import in not or quote raise receive require rescue super try unless unquote use when with"),
	("Awk", "awk", Family::Hash, "BEGIN END break continue delete do else exit for function getline if in next print printf return while"),
	("Visual Basic", "vb vbs bas", Family::Basic, "And As Boolean ByRef ByVal Call Case Catch Class Const Dim Do Each Else ElseIf End Enum Error Exit Explicit Finally For Function Get If Implements Imports In Inherits Integer Is Loop Me Mod Module Namespace New Next Not Nothing Object On Option Or Private Property Protected Public ReDim Resume Return Select Set Shared String Sub Then To Try Until Wend While With"),
];

fn grammar(Name: &str, Family: Family, Words: &str) -> String {

	let mut Rules: Vec<(&str, &str)> = Vec::new();
	let mut Spans: Vec<(&str, &str, &str)> = Vec::new();
	match Family {
		Family::C | Family::Script | Family::Css => {
			Rules.push((r"(?<!:)//.*$", "comment.line"));
			Spans.push((r"/\*", r"\*/", "comment.block"));
		}
		Family::PowerShell => {
			Spans.push(("<#", "#>", "comment.block"));
			Rules.push(("#.*$", "comment.line"));
		}
		Family::Hash => Rules.push((r"(?<!\S)#.*$", "comment.line")),
		Family::Ini => Rules.push((r"(^|(?<=\s))[#;].*$", "comment.line")),
		Family::Basic => Rules.push(("'.*$", "comment.line")),
	}
	Spans.push(("\"", "\"|$", "string.quoted.double"));
	if Family == Family::Script {
		Spans.push(("`", "`", "string.quoted.other"));
	}
	if !matches!(Family, Family::Basic | Family::Ini) {
		Spans.push(("'", "'|$", "string.quoted.single"));
	}
	if Family == Family::Ini {
		Rules.push((r"(?<=[=,\[]|[=,\[]\s)'[^']*'", "string.quoted.single"));
		Rules.push((r"^\s*\[.*?\]+", "entity.name.function"));
		Rules.push((r#"^\s*[^=:\s"'\[][^=:]*?(?=\s*[=:])"#, "entity.name.tag"));
	}
	if Family == Family::Css {
		Rules.push((r"@[\w-]+", "keyword.control"));
		Rules.push((r"#[0-9a-fA-F]{3,8}\b(?=[^{]*(;|$))", "constant.numeric"));
		Rules.push((r"[\w-]+(?=\s*:[^:{]*(;|$))", "support.type.property-name"));
		Rules.push((r"[.#&][\w-]+", "entity.name.class"));
		Rules.push((r"\b\d+(\.\d+)?(px|r?em|%|vh|vw|s|ms|deg|fr|pt)?", "constant.numeric"));
	}
	if matches!(Family, Family::PowerShell | Family::Css) {
		Rules.push((r"\$[\w:-]+", "variable.other"));
	}
	if Family == Family::PowerShell {
		Rules.push((r"(?<=\s)-(?i:eq|ne|gt|lt|ge|le|like|match|and|or|not|in|contains|replace|split|join|is|as)\b", "keyword.operator"));
		Rules.push((r"\b[A-Z]\w+-[A-Z]\w+\b", "support.function"));
	}
	let AnyCase = if matches!(Family, Family::PowerShell | Family::Basic) { "(?i)" } else { "" };
	let Words = format!(r"{AnyCase}\b({})\b", Words.split_whitespace().collect::<Vec<_>>().join("|"));
	if Words.len() > AnyCase.len() + 6 {
		Rules.push((&Words, "keyword.control"));
	}
	Rules.push((r"(?i)\b(true|false|null|nil|undefined|NaN|on|off|yes|no)\b(?!\s*[=:(])", "constant.language"));
	Rules.push((r"\b(0[xX][0-9a-fA-F_]+|0[bB][01_]+|\d[\d_]*(\.\d[\d_]*)?([eE][+-]?\d+)?)\b", "constant.numeric"));
	if !matches!(Family, Family::Ini | Family::Css) {
		Rules.push((r"\b[A-Za-z_]\w*(?=\s*\()", "entity.name.function"));
		Rules.push((r"\b[A-Z][a-z]\w*\b", "support.class"));
	}
	let Quoted = |s: &str| format!("'{}'", s.replace('\'', "''"));
	let mut Out = format!("%YAML 1.2\n---\nname: {Name}\nscope: source.own\ncontexts:\n  main:\n");
	for (Start, End, Scope) in &Spans {
		Out += &format!("    - match: {}\n      push:\n        - meta_scope: {Scope}\n", Quoted(Start));
		if Scope.starts_with("string") && !matches!(Family, Family::PowerShell | Family::Basic) {
			Out += "        - match: '\\\\.'\n          scope: constant.character.escape\n";
		}
		Out += &format!("        - match: {}\n          pop: true\n", Quoted(End));
	}
	for (Find, Scope) in &Rules {
		Out += &format!("    - match: {}\n      scope: {Scope}\n", Quoted(Find));
	}
	Out

}

fn own(Ext: &str) -> Option<&'static SyntaxSet> {

	static SETS: [OnceLock<SyntaxSet>; OWN.len()] = [const { OnceLock::new() }; OWN.len()];
	let I = OWN.iter().position(|(_, Exts, ..)| Exts.split(' ').any(|E| E == Ext))?;
	let (Name, _, Family, Words) = OWN[I];
	Some(SETS[I].get_or_init(|| {
		let mut Set = SyntaxSetBuilder::new();
		match SyntaxDefinition::load_from_str(&grammar(Name, Family, Words), true, Some(Name)) {
			Ok(Def) => Set.add(Def),
			Err(E) => log::error!("look: the {Name} grammar does not load: {E}"),
		}
		Set.build()
	}))

}

fn bundled() -> &'static SyntaxSet {

	static SET: OnceLock<SyntaxSet> = OnceLock::new();
	SET.get_or_init(SyntaxSet::load_defaults_newlines)

}

pub(crate) fn find(path: &Path, FirstLine: &str) -> Option<(&'static SyntaxSet, &'static SyntaxReference)> {

	let Part = |s: Option<&std::ffi::OsStr>| s.and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
	let Ext = Part(path.extension());
	let Name = Part(path.file_name());
	let Ext = SAME_AS.iter().find(|(E, _)| *E == Ext).map_or(Ext.as_str(), |(_, Same)| Same);
	let By = |Word: &str| match own(Word) {
		Some(Set) => Set.syntaxes().first().map(|s| (Set, s)),
		None => bundled().find_syntax_by_extension(Word).map(|s| (bundled(), s)),
	};
	let Found = By(Ext).or_else(|| By(Name.trim_start_matches('.'))).or_else(|| path.file_name().and_then(|N| N.to_str()).and_then(By));
	let Found = Found.or_else(|| bundled().find_syntax_by_first_line(FirstLine).map(|s| (bundled(), s)))?;
	(Found.1.name != "Plain Text").then_some(Found)

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::look::viewers::text::{EXTENSIONS, syntax_highlight};

	fn name_of(File: &str) -> Option<&'static str> {
		find(Path::new(File), "").map(|(_, s)| s.name.as_str())
	}

	#[test]
	fn every_grammar_of_our_own_loads_and_no_type_is_listed_twice() {

		let mut Seen = std::collections::HashSet::new();
		for (Name, Exts, ..) in OWN {
			for Ext in Exts.split(' ') {
				assert!(Seen.insert(Ext), "{Ext} twice");
				assert_eq!(name_of(&format!("a.{Ext}")), Some(*Name), "{Ext}");
			}
		}
		for (Ext, Same) in SAME_AS {
			assert!(Seen.insert(Ext), "{Ext} twice");
			assert!(bundled().find_syntax_by_extension(Same).is_some(), "{Same}");
		}

	}

	#[test]
	fn a_file_is_known_by_its_whole_name_and_by_its_first_line() {

		assert_eq!(name_of("Dockerfile"), Some("Dockerfile"));
		assert_eq!(name_of("Makefile"), Some("Makefile"));
		assert_eq!(name_of(".editorconfig"), Some("INI"));
		assert_eq!(name_of("A.TS"), Some("TypeScript"));
		assert_eq!(name_of("notes.txt"), None);
		assert!(find(Path::new("run"), "#!/bin/bash").is_some());

	}

	#[test]
	fn the_code_types_directlook_opens_have_colours() {

		let Plain = ["txt", "log", "csv", "tsv", "srt", "vtt", "ass", "nfo", "adoc", "asm", "fs", "sed", "sln", "make", "gitignore", "gitattributes"];
		let Without: Vec<_> = EXTENSIONS.iter().filter(|E| !Plain.contains(E) && name_of(&format!("a.{E}")).is_none()).collect();
		assert!(Without.is_empty(), "{Without:?}");

	}

	fn colour(Ext: &str, Text: &str, Word: &str) -> u32 {

		let Spans = syntax_highlight(Path::new(&format!("a.{Ext}")), Text, true).unwrap();
		let (Line, At) = Text.lines().enumerate().find_map(|(I, L)| L.find(Word).map(|At| (I, At))).unwrap();
		Spans[Line].iter().find(|(R, _)| R.contains(&At)).unwrap().1

	}

	#[test]
	fn comments_strings_and_words_of_typescript_are_told_apart() {

		let Text = "/* one\ntwo */ const name: string = \"it\";\nplain // note\n`a\nb` done\n";
		let (Comment, Plain) = (colour("ts", Text, "one"), colour("ts", Text, "plain"));
		assert_ne!(Comment, Plain);
		assert_eq!(colour("ts", Text, "two"), Comment, "a comment over two lines");
		assert_eq!(colour("ts", Text, "note"), Comment);
		assert_ne!(colour("ts", Text, "const"), Plain);
		let String = colour("ts", Text, "it");
		assert_ne!(String, Plain);
		assert_eq!(colour("ts", Text, "b`"), String, "a string between backticks over two lines");
		assert_eq!(colour("ts", Text, "done"), Plain);

	}

	#[test]
	fn an_apostrophe_in_the_text_of_a_page_colours_no_more_than_its_line() {
		assert_eq!(colour("jsx", "<p>don't</p>\nplain\n", "plain"), colour("jsx", "plain\n", "plain"));
	}

	#[test]
	fn a_settings_file_has_its_sections_names_and_comments() {

		let Text = "# note\n[Main]\npath = C:\\x\nword\n";
		let Plain = colour("toml", Text, "word");
		for Part in ["note", "[Main]", "path"] {
			assert_ne!(colour("toml", Text, Part), Plain, "{Part}");
		}
		let Quoted = "a = 'C:\\x'\nb = \"y\"\nword\n";
		assert_eq!(colour("toml", Quoted, "C:"), colour("toml", Quoted, "y"));
		assert_eq!(colour("ini", "a = it's\nword\n", "word"), colour("ini", "word\n", "word"));

	}
}
