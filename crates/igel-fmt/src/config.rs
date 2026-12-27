//! The options of rustfmt, with its names, values and defaults.
//!
//! The options that are stable in rustfmt can be set by `rustfmt.toml`. The others exist because
//! rustfmt's layout depends on them, and for the tests taken from there.

use std::fmt;

pub use crate::syntax::symbol::Edition;
/// The edition whose style guide applies.
pub type StyleEdition = Edition;

/// A type an option can have.
trait OptionValue: Sized {
    fn from_toml(value: &toml::Value) -> Option<Self>;
    fn expected() -> String;
}

impl OptionValue for bool {
    fn from_toml(value: &toml::Value) -> Option<bool> {
        value.as_bool()
    }

    fn expected() -> String {
        "true or false".into()
    }
}

impl OptionValue for usize {
    fn from_toml(value: &toml::Value) -> Option<usize> {
        value.as_integer()?.try_into().ok()
    }

    fn expected() -> String {
        "a number".into()
    }
}

macro_rules! option_enums {
    ($($(#[$meta:meta])* $name:ident { $($variant:ident $(= $text:literal)?,)* })*) => {$(
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum $name { $($variant,)* }

        option_enum_value!($name { $($variant $(= $text)?,)* });
    )*};
}

macro_rules! option_enum_value {
    ($name:ident { $($variant:ident $(= $text:literal)?,)* }) => {
        impl OptionValue for $name {
            fn from_toml(value: &toml::Value) -> Option<$name> {
                let text = value.as_str()?;
                $(if text.eq_ignore_ascii_case(option_enum_value!(@text $variant $($text)?)) {
                    return Some($name::$variant);
                })*
                None
            }

            fn expected() -> String {
                let names = [$(option_enum_value!(@text $variant $($text)?),)*];
                format!("one of {}", names.map(|n| format!("\"{n}\"")).join(", "))
            }
        }
    };
    (@text $variant:ident $text:literal) => { $text };
    (@text $variant:ident) => { stringify!($variant) };
}

option_enum_value!(Edition {
    Edition2015 = "2015",
    Edition2018 = "2018",
    Edition2021 = "2021",
    Edition2024 = "2024",
});

option_enums! {
    NewlineStyle { Auto, Windows, Unix, Native, }
    /// Where the opening brace of an item goes.
    BraceStyle { AlwaysNextLine, PreferSameLine, SameLineWhere, }
    /// Where the braces of `if`, `while` and the like go.
    ControlBraceStyle { AlwaysSameLine, ClosingNextLine, AlwaysNextLine, }
    IndentStyle { Visual, Block, }
    Density { Compressed, Tall, Vertical, }
    TypeDensity { Compressed, Wide, }
    Heuristics { Off, Max, Default, }
    DocCodeHeuristics { Inherit, Off, Max, Default, }
    GroupImportsTactic { Preserve, StdExternalCrate, One, }
    ImportGranularity { Preserve, Crate, Module, Item, One, }
    HexLiteralCase { Preserve, Upper, Lower, }
    FloatLiteralTrailingZero { Preserve, Always, IfNoPostfix, Never, }
    Version { One, Two, }
    MatchArmLeadingPipe { Always, Never, Preserve, }
    SeparatorTactic { Always, Never, Vertical, }
    /// Whether a separator goes to the end of a line or to the start of the next one.
    SeparatorPlace { Front, Back, }
}

impl DocCodeHeuristics {
    pub fn to_heuristics(self) -> Option<Heuristics> {
        match self {
            DocCodeHeuristics::Inherit => None,
            DocCodeHeuristics::Off => Some(Heuristics::Off),
            DocCodeHeuristics::Max => Some(Heuristics::Max),
            DocCodeHeuristics::Default => Some(Heuristics::Default),
        }
    }
}

impl Density {
    pub fn to_list_tactic(self, len: usize) -> ListTactic {
        match self {
            Density::Compressed => ListTactic::Mixed,
            Density::Tall => ListTactic::HorizontalVertical,
            Density::Vertical if len == 1 => ListTactic::Horizontal,
            Density::Vertical => ListTactic::Vertical,
        }
    }
}

/// How the items of a list are laid out.
#[derive(Eq, PartialEq, Debug, Copy, Clone)]
pub enum DefinitiveListTactic {
    Vertical,
    Horizontal,
    Mixed,
    /// The first items as those of a format macro: this many on the first line, the rest mixed.
    SpecialMacro(usize),
}

impl DefinitiveListTactic {
    pub fn ends_with_newline(&self, indent_style: IndentStyle) -> bool {
        match indent_style {
            IndentStyle::Block => *self != DefinitiveListTactic::Horizontal,
            IndentStyle::Visual => false,
        }
    }
}

/// How the items of a list may be laid out.
#[derive(Eq, PartialEq, Debug, Copy, Clone)]
pub enum ListTactic {
    Vertical,
    Horizontal,
    /// One line if everything fits on it, one item per line otherwise.
    HorizontalVertical,
    /// The same with another limit than the width of the line.
    LimitedHorizontalVertical(usize),
    /// As many items on a line as fit.
    Mixed,
}

impl OptionValue for ListTactic {
    fn from_toml(value: &toml::Value) -> Option<ListTactic> {
        Some(match value.as_str()? {
            "Vertical" => ListTactic::Vertical,
            "Horizontal" => ListTactic::Horizontal,
            "HorizontalVertical" => ListTactic::HorizontalVertical,
            "Mixed" => ListTactic::Mixed,
            _ => return None,
        })
    }

    fn expected() -> String {
        "one of \"Vertical\", \"Horizontal\", \"HorizontalVertical\", \"Mixed\"".into()
    }
}

impl SeparatorTactic {
    pub fn from_bool(b: bool) -> SeparatorTactic {
        if b {
            SeparatorTactic::Always
        } else {
            SeparatorTactic::Never
        }
    }
}

impl SeparatorPlace {
    pub fn is_front(self) -> bool {
        self == SeparatorPlace::Front
    }

    pub fn is_back(self) -> bool {
        self == SeparatorPlace::Back
    }

    pub fn from_tactic(
        default: SeparatorPlace,
        tactic: DefinitiveListTactic,
        sep: &str,
    ) -> SeparatorPlace {
        match tactic {
            DefinitiveListTactic::Vertical => default,
            _ if sep == "," => SeparatorPlace::Back,
            _ => default,
        }
    }
}

macro_rules! options {
    ($($stability:ident $name:ident: $ty:ty = $default:expr;)*) => {
        #[derive(Clone, Debug)]
        pub struct Config {
            $($name: $ty,)*
        }

        impl Default for Config {
            fn default() -> Config {
                Config { $($name: $default,)* }
            }
        }

        impl Config {
            $(
                #[allow(dead_code)]
                pub fn $name(&self) -> $ty {
                    self.$name
                }
            )*

            /// Sets an option by name; the error tells what is wrong with it.
            fn set_value(&mut self, key: &str, value: &toml::Value) -> Result<(), OptionError> {
                match key {
                    $(stringify!($name) => match OptionValue::from_toml(value) {
                        Some(value) => self.$name = value,
                        None => {
                            return Err(OptionError::Invalid(<$ty as OptionValue>::expected()));
                        }
                    },)*
                    _ => return Err(OptionError::Unknown),
                }
                Ok(())
            }

            fn is_stable(key: &str) -> bool {
                match key {
                    $(stringify!($name) => stringify!($stability) == "stable",)*
                    _ => false,
                }
            }
        }

        /// Changes options one by one.
        pub struct ConfigSetter<'a>(&'a mut Config);

        #[allow(dead_code)]
        impl ConfigSetter<'_> {
            $(pub fn $name(&mut self, value: $ty) {
                self.0.$name = value;
            })*
        }
    };
}

enum OptionError {
    Unknown,
    Invalid(String),
}

options! {
    stable max_width: usize = 100;
    stable hard_tabs: bool = false;
    stable tab_spaces: usize = 4;
    stable newline_style: NewlineStyle = NewlineStyle::Auto;
    unstable indent_style: IndentStyle = IndentStyle::Block;
    stable use_small_heuristics: Heuristics = Heuristics::Default;
    stable fn_call_width: usize = 60;
    stable attr_fn_like_width: usize = 70;
    stable struct_lit_width: usize = 18;
    stable struct_variant_width: usize = 35;
    stable array_width: usize = 60;
    stable chain_width: usize = 60;
    stable single_line_if_else_max_width: usize = 50;
    stable single_line_let_else_max_width: usize = 50;
    unstable wrap_comments: bool = false;
    unstable format_code_in_doc_comments: bool = false;
    unstable doc_comment_code_block_width: usize = 100;
    unstable doc_comment_code_block_small_heuristics: DocCodeHeuristics =
        DocCodeHeuristics::Inherit;
    unstable comment_width: usize = 80;
    unstable normalize_comments: bool = false;
    unstable normalize_doc_attributes: bool = false;
    unstable format_strings: bool = false;
    unstable format_macro_matchers: bool = false;
    unstable format_macro_bodies: bool = true;
    unstable hex_literal_case: HexLiteralCase = HexLiteralCase::Preserve;
    unstable float_literal_trailing_zero: FloatLiteralTrailingZero =
        FloatLiteralTrailingZero::Preserve;
    unstable empty_item_single_line: bool = true;
    unstable struct_lit_single_line: bool = true;
    unstable fn_single_line: bool = false;
    unstable where_single_line: bool = false;
    unstable imports_indent: IndentStyle = IndentStyle::Block;
    unstable imports_layout: ListTactic = ListTactic::Mixed;
    unstable imports_granularity: ImportGranularity = ImportGranularity::Preserve;
    unstable group_imports: GroupImportsTactic = GroupImportsTactic::Preserve;
    unstable merge_imports: bool = false;
    stable reorder_imports: bool = true;
    stable reorder_modules: bool = true;
    unstable reorder_impl_items: bool = false;
    unstable type_punctuation_density: TypeDensity = TypeDensity::Wide;
    unstable space_before_colon: bool = false;
    unstable space_after_colon: bool = true;
    unstable spaces_around_ranges: bool = false;
    unstable binop_separator: SeparatorPlace = SeparatorPlace::Front;
    stable remove_nested_parens: bool = true;
    unstable combine_control_expr: bool = true;
    stable short_array_element_width_threshold: usize = 10;
    unstable overflow_delimited_expr: bool = false;
    unstable struct_field_align_threshold: usize = 0;
    unstable enum_discrim_align_threshold: usize = 0;
    unstable match_arm_blocks: bool = true;
    stable match_arm_leading_pipes: MatchArmLeadingPipe = MatchArmLeadingPipe::Never;
    unstable match_arm_indent: bool = true;
    unstable force_multiline_blocks: bool = false;
    stable fn_params_layout: Density = Density::Tall;
    unstable brace_style: BraceStyle = BraceStyle::SameLineWhere;
    unstable control_brace_style: ControlBraceStyle = ControlBraceStyle::AlwaysSameLine;
    unstable trailing_semicolon: bool = true;
    unstable trailing_comma: SeparatorTactic = SeparatorTactic::Vertical;
    stable match_block_trailing_comma: bool = false;
    unstable blank_lines_upper_bound: usize = 1;
    unstable blank_lines_lower_bound: usize = 0;
    stable edition: Edition = Edition::Edition2015;
    stable style_edition: StyleEdition = StyleEdition::Edition2015;
    unstable inline_attribute_width: usize = 0;
    unstable format_generated_files: bool = true;
    unstable generated_marker_line_search_limit: usize = 5;
    stable merge_derives: bool = true;
    stable use_try_shorthand: bool = false;
    stable use_field_init_shorthand: bool = false;
    stable force_explicit_abi: bool = true;
    unstable condense_wildcard_suffixes: bool = false;
    stable disable_all_formatting: bool = false;
    unstable skip_children: bool = false;
    unstable error_on_line_overflow: bool = false;
    unstable error_on_unformatted: bool = false;
}

/// Options of rustfmt that decide about its messages; they are accepted and do nothing.
const WITHOUT_EFFECT: &[&str] = &["print_misformatted_file_names"];

const WIDTHS: &[&str] = &[
    "fn_call_width",
    "attr_fn_like_width",
    "struct_lit_width",
    "struct_variant_width",
    "array_width",
    "chain_width",
    "single_line_if_else_max_width",
    "single_line_let_else_max_width",
];

/// What a configuration file says that is not followed.
#[derive(Clone, Debug, PartialEq)]
pub enum ConfigProblem {
    /// Left out; the default applies.
    Ignored(String),
    Error(String),
}

impl fmt::Display for ConfigProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigProblem::Ignored(text) | ConfigProblem::Error(text) => f.write_str(text),
        }
    }
}

impl Config {
    /// The defaults for code of an edition, which has the style of that edition.
    pub fn new(edition: Edition) -> Config {
        Config {
            edition,
            style_edition: edition,
            ..Config::default()
        }
    }

    pub fn set(&mut self) -> ConfigSetter<'_> {
        ConfigSetter(self)
    }

    /// The options of a `rustfmt.toml`. `edition` is that of the package; an edition in the file
    /// is for code without one. With `unstable`, also options that need a nightly rustfmt.
    pub fn from_toml(
        text: &str,
        edition: Option<Edition>,
        unstable: bool,
    ) -> (Config, Vec<ConfigProblem>) {
        let mut config = Config::new(edition.unwrap_or_default());
        let mut problems = Vec::new();
        let table = match text.parse::<toml::Table>() {
            Ok(table) => table,
            Err(e) => return (config, vec![ConfigProblem::Error(e.to_string())]),
        };
        let mut given = Vec::new();
        for (key, value) in &table {
            let key = match key.as_str() {
                "fn_args_layout" => "fn_params_layout",
                key => key,
            };
            if WITHOUT_EFFECT.contains(&key) {
                continue;
            }
            if key == "version" {
                if unstable && !table.contains_key("style_edition") {
                    given.push("style_edition");
                    config.style_edition = match Version::from_toml(value) {
                        Some(Version::Two) => StyleEdition::Edition2024,
                        _ => StyleEdition::Edition2015,
                    };
                    continue;
                }
            } else if !unstable && Config::is_known(key) && !Config::is_stable(key) {
                problems.push(ConfigProblem::Ignored(format!(
                    "`{key} = {value}` is ignored: the option is unstable in rustfmt"
                )));
                continue;
            }
            match config.set_value(key, value) {
                Ok(()) => given.push(key),
                Err(OptionError::Unknown) => problems.push(ConfigProblem::Ignored(format!(
                    "`{key} = {value}` is ignored: there is no such option"
                ))),
                Err(OptionError::Invalid(expected)) => problems.push(ConfigProblem::Error(
                    format!("invalid value for `{key}`: {value}, expected {expected}"),
                )),
            }
        }
        if let Some(edition) = edition {
            config.edition = edition;
        }
        if !given.contains(&"style_edition") {
            config.style_edition = config.edition;
        }
        config.derive_widths(&given, &mut problems);
        if config.merge_imports && !given.contains(&"imports_granularity") {
            config.imports_granularity = ImportGranularity::Crate;
        }
        (config, problems)
    }

    fn is_known(key: &str) -> bool {
        const NOT_FOLLOWED: &[&str] = &["ignore", "required_version", "skip_macro_invocations"];
        let mut config = Config::default();
        NOT_FOLLOWED.contains(&key)
            || !matches!(
                config.set_value(key, &toml::Value::Boolean(true)),
                Err(OptionError::Unknown)
            )
    }

    /// The widths of "small" things follow from `max_width` where they are not given.
    fn derive_widths(&mut self, given: &[&str], problems: &mut Vec<ConfigProblem>) {
        let max_width = self.max_width;
        let mut widths = self.small_widths(self.use_small_heuristics);
        for (i, (key, own)) in WIDTHS.iter().zip(self.widths_mut()).enumerate() {
            if !given.contains(key) {
                *own = widths[i];
            } else if *own > max_width {
                problems.push(ConfigProblem::Ignored(format!(
                    "`{key}` cannot have a value that exceeds `max_width`, which is used instead"
                )));
                *own = max_width;
            }
            widths[i] = *own;
        }
    }

    fn small_widths(&self, heuristics: Heuristics) -> [usize; 8] {
        let max_width = self.max_width;
        match heuristics {
            Heuristics::Off => [usize::MAX, usize::MAX, 0, 0, usize::MAX, usize::MAX, 0, 0],
            Heuristics::Max => [max_width; 8],
            Heuristics::Default => {
                let ratio = if max_width > 100 {
                    (max_width as f32 / 100.0 * 10.0).round() / 10.0
                } else {
                    1.0
                };
                [60.0, 70.0, 18.0, 35.0, 60.0, 60.0, 50.0, 50.0]
                    .map(|width: f32| (width * ratio).round() as usize)
            }
        }
    }

    fn widths_mut(&mut self) -> [&mut usize; 8] {
        [
            &mut self.fn_call_width,
            &mut self.attr_fn_like_width,
            &mut self.struct_lit_width,
            &mut self.struct_variant_width,
            &mut self.array_width,
            &mut self.chain_width,
            &mut self.single_line_if_else_max_width,
            &mut self.single_line_let_else_max_width,
        ]
    }

    /// Replaces all widths of "small" things.
    pub fn set_heuristics(&mut self, heuristics: Heuristics) {
        self.use_small_heuristics = heuristics;
        let widths = self.small_widths(heuristics);
        for (own, width) in self.widths_mut().into_iter().zip(widths) {
            *own = width;
        }
    }
}
