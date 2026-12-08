//! The themes and text colour sets that come with CodeCraft.

use egui::Color32;

use crate::{Palette, Syntax, readable};

const fn c(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Every theme, by name. The first three are in the toolbar's theme menu.
pub const THEMES: [(&str, Palette); 12] = [
    ("Dark", DARK),
    ("Light", LIGHT),
    ("Forest", FOREST),
    ("Black", BLACK),
    ("Midnight", MIDNIGHT),
    ("Ocean", OCEAN),
    ("Ember", EMBER),
    ("Slate", SLATE),
    ("Frosted", FROSTED),
    ("Violet", VIOLET),
    ("Paper", PAPER),
    ("Contrast", CONTRAST),
];

/// Neutral charcoal; brand green only on accents. The default.
pub const DARK: Palette = Palette {
    shell: c(0x2A2C30),
    panel: c(0x222327),
    editor: c(0x1C1D20),
    raised: c(0x2B2D31),
    hover: c(0x33353A),
    line: c(0x3A3C41),
    line_soft: c(0x303236),
    text: c(0xDFE1E5),
    muted: c(0xA3A7AF),
    faint: c(0x9A9EA6),
    select: c(0x1E5A45),
    select_soft: c(0x1F4337),
    caret_line: c(0x232528),
    indicator: c(0x5BE0B0),
    line_number: c(0x82868E),
    caret: c(0xFFD54A),
    link: c(0x7FDDBA),
    ok: c(0x5BD6A2),
    warn: c(0xE8BE4E),
    error: c(0xF28B82),
    modified: c(0xE2B33C),
    modified_text: c(0xE8BE4E),
    added: c(0x4FCB97),
    added_text: c(0x5BD6A2),
    removed: c(0x8E939B),
    syntax: Syntax {
        plain: c(0xDFE1E5),
        punct: c(0xA3A7AF),
        keyword: c(0x6FD3AA),
        string: c(0xE2C27A),
        type_name: c(0x7DC4E4),
        number: c(0xE59A73),
        comment: c(0x878C95),
        function: c(0xF0F1F3),
        constant: c(0xC4A7F0),
    },
};

/// Pale mint planes.
pub const LIGHT: Palette = Palette {
    shell: c(0xDCEDE5),
    panel: c(0xEAF5F0),
    editor: c(0xFAFDFB),
    raised: c(0xFFFFFF),
    hover: c(0xD4E9DF),
    line: c(0xBCD8CC),
    line_soft: c(0xCFE3DA),
    text: c(0x0E3328),
    muted: c(0x3F6457),
    faint: c(0x4F7366),
    select: c(0xBDE7D6),
    select_soft: c(0xD0EEE2),
    caret_line: c(0xEEF7F2),
    indicator: c(0x0E8C60),
    line_number: c(0x557A6D),
    caret: c(0xA06A00),
    link: c(0x0B7350),
    ok: c(0x0B7A54),
    warn: c(0x8A5A00),
    error: c(0xC2362B),
    modified: c(0xC08A00),
    modified_text: c(0x8F5E00),
    added: c(0x16A472),
    added_text: c(0x0B7350),
    removed: c(0x8C9A95),
    syntax: Syntax {
        plain: c(0x0E3328),
        punct: c(0x3F6457),
        keyword: c(0x0A6E4C),
        string: c(0x8A5A00),
        type_name: c(0x1D6A94),
        number: c(0xA64B17),
        comment: c(0x52766A),
        function: c(0x0E3328),
        constant: c(0x6A48B0),
    },
};

/// The app icon's green window.
pub const FOREST: Palette = Palette {
    shell: c(0x03130D),
    panel: c(0x082A20),
    editor: c(0x0F3D30),
    raised: c(0x14493A),
    hover: c(0x17513F),
    line: c(0x1E5C48),
    line_soft: c(0x174D3C),
    text: c(0xE8F3EE),
    muted: c(0x9CC2B3),
    faint: c(0x94BCAC),
    select: c(0x1F6B52),
    select_soft: c(0x185A45),
    caret_line: c(0x123F33),
    indicator: c(0xA8EAD3),
    line_number: c(0x86B09F),
    caret: c(0xFFD54A),
    link: c(0xA8EAD3),
    ok: c(0x5BE0B0),
    warn: c(0xFFD54A),
    error: c(0xFF9384),
    modified: c(0xFFD54A),
    modified_text: c(0xFFD54A),
    added: c(0x5BE0B0),
    added_text: c(0x5BE0B0),
    removed: c(0xE3E9E7),
    syntax: Syntax {
        plain: c(0xE8F3EE),
        punct: c(0x9CC2B3),
        keyword: c(0x7FDDBA),
        string: c(0xF2D16B),
        type_name: c(0x9AD9EE),
        number: c(0xF5B48A),
        comment: c(0x86AE9E),
        function: c(0xFFFFFF),
        constant: c(0xD9C7FF),
    },
};

/// Completely black, with grey hairlines between the panels.
const BLACK: Palette = Palette {
    shell: c(0x000000),
    panel: c(0x000000),
    editor: c(0x000000),
    raised: c(0x101112),
    hover: c(0x1C1D1F),
    line: c(0x35373A),
    line_soft: c(0x26282A),
    muted: c(0x9CA0A7),
    faint: c(0x8F939A),
    select: c(0x17503D),
    select_soft: c(0x12382C),
    caret_line: c(0x0D0E0F),
    ..DARK
};

/// Near-black navy.
const MIDNIGHT: Palette = Palette {
    shell: c(0x121C33),
    panel: c(0x0A0C31),
    editor: c(0x000A16),
    raised: c(0x131D36),
    hover: c(0x1A2747),
    line: c(0x2B2B4A),
    line_soft: c(0x222B47),
    text: c(0xD6DCEB),
    muted: c(0x97A3BF),
    faint: c(0x8C98B4),
    select: c(0x08286B),
    select_soft: c(0x0A2250),
    caret_line: c(0x061627),
    indicator: c(0x5AA2FF),
    line_number: c(0x6F80A3),
    link: c(0x7DB5FF),
    syntax: Syntax {
        plain: c(0xC3CFE6),
        punct: c(0x97A3BF),
        keyword: c(0x6C9BF5),
        string: c(0x5FC9A8),
        type_name: c(0xF0C674),
        number: c(0xF78C8C),
        comment: c(0x6D7FA6),
        function: c(0xE3B8FF),
        constant: c(0x7FD6F2),
    },
    ..DARK
};

/// Deep sea blue.
const OCEAN: Palette = Palette {
    shell: c(0x001126),
    panel: c(0x001C40),
    editor: c(0x002451),
    raised: c(0x0A3266),
    hover: c(0x10396F),
    line: c(0x1D4A82),
    line_soft: c(0x123A6C),
    text: c(0xEAF2FF),
    muted: c(0xA4BCDD),
    faint: c(0x9AB3D6),
    select: c(0x0E5A94),
    select_soft: c(0x0B4578),
    caret_line: c(0x062D5F),
    indicator: c(0x6CB8FF),
    line_number: c(0x86A4CB),
    link: c(0x8CC8FF),
    error: c(0xFF9DA4),
    removed: c(0xA9B5C5),
    syntax: Syntax {
        plain: c(0xEAF2FF),
        punct: c(0xA4BCDD),
        keyword: c(0xEBBBFF),
        string: c(0xD1F1A9),
        type_name: c(0xFFEEAD),
        number: c(0xFFC58F),
        comment: c(0x8C9FCB),
        function: c(0xBBDAFF),
        constant: c(0xFF9DA4),
    },
    ..DARK
};

/// Dark red, with a bright red frame.
const EMBER: Palette = Palette {
    shell: c(0x640404),
    panel: c(0x2B0000),
    editor: c(0x390000),
    raised: c(0x4D0B0B),
    hover: c(0x5E1414),
    line: c(0x7A2626),
    line_soft: c(0x5C1616),
    text: c(0xFBEDEB),
    muted: c(0xE3B5B0),
    faint: c(0xD8A8A3),
    select: c(0x842E2E),
    select_soft: c(0x661C1C),
    caret_line: c(0x450808),
    indicator: c(0xFF8F7A),
    line_number: c(0xC08C88),
    link: c(0xFFB09F),
    error: c(0xFFB3AA),
    removed: c(0xC9B8B6),
    syntax: Syntax {
        plain: c(0xFBEDEB),
        punct: c(0xE3B5B0),
        keyword: c(0xFF9A85),
        string: c(0xF5D68A),
        type_name: c(0x9BD5E8),
        number: c(0xFFC08A),
        comment: c(0xC2908B),
        function: c(0xFFFFFF),
        constant: c(0xE5BDFF),
    },
    ..DARK
};

/// Soft blue-grey.
const SLATE: Palette = Palette {
    shell: c(0x191D21),
    panel: c(0x1F2428),
    editor: c(0x24292E),
    raised: c(0x2F363D),
    hover: c(0x343B42),
    line: c(0x444D56),
    line_soft: c(0x393E42),
    text: c(0xE1E4E8),
    muted: c(0xA9B1BA),
    faint: c(0x9FA8B2),
    select: c(0x1F4F7A),
    select_soft: c(0x2A4259),
    caret_line: c(0x2B3036),
    indicator: c(0x79B8FF),
    line_number: c(0x8A949E),
    link: c(0x79B8FF),
    syntax: Syntax {
        plain: c(0xE1E4E8),
        punct: c(0xB7BEC6),
        keyword: c(0xF97583),
        string: c(0x9ECBFF),
        type_name: c(0xFFAB70),
        number: c(0x79B8FF),
        comment: c(0x8B949E),
        function: c(0xB392F0),
        constant: c(0x79B8FF),
    },
    ..DARK
};

/// Cool blue-grey with icy accents.
const FROSTED: Palette = Palette {
    shell: c(0x252A35),
    panel: c(0x2A303C),
    editor: c(0x2E3441),
    raised: c(0x434C5F),
    hover: c(0x394151),
    line: c(0x465065),
    line_soft: c(0x3A4253),
    text: c(0xD8DEE9),
    muted: c(0xB2BDCE),
    faint: c(0x9AA5B8),
    select: c(0x3F6285),
    select_soft: c(0x3C4C62),
    caret_line: c(0x343B4A),
    indicator: c(0x88C0D0),
    line_number: c(0x909DB7),
    caret: c(0xD8DEE9),
    link: c(0x88C0D0),
    ok: c(0xA3BE8C),
    warn: c(0xEBCB8B),
    error: c(0xF2A3A9),
    modified: c(0xEBCB8B),
    modified_text: c(0xEBCB8B),
    added: c(0xA3BE8C),
    added_text: c(0xA3BE8C),
    removed: c(0xBF616A),
    syntax: Syntax {
        plain: c(0xD8DEE9),
        punct: c(0xECEFF4),
        keyword: c(0x81A1C1),
        string: c(0xA3BE8C),
        type_name: c(0x8FBCBB),
        number: c(0xB790B0),
        comment: c(0x959DAE),
        function: c(0x88C0D0),
        constant: c(0xD8DEE9),
    },
};

/// Dusky purple.
const VIOLET: Palette = Palette {
    shell: c(0x17131F),
    panel: c(0x1F1A2B),
    editor: c(0x272136),
    raised: c(0x322A45),
    hover: c(0x3A3150),
    line: c(0x4A3F66),
    line_soft: c(0x3A3251),
    text: c(0xEEE9F8),
    muted: c(0xB5AACB),
    faint: c(0xABA0C2),
    select: c(0x573F8C),
    select_soft: c(0x43346A),
    caret_line: c(0x2F2841),
    indicator: c(0xC3A1FF),
    line_number: c(0x968BAF),
    link: c(0xCDB1FF),
    syntax: Syntax {
        plain: c(0xEEE9F8),
        punct: c(0xB5AACB),
        keyword: c(0xF08FC6),
        string: c(0xF0D98C),
        type_name: c(0x8CDDF0),
        number: c(0xC9A6FF),
        comment: c(0x978CB2),
        function: c(0x8EEBA8),
        constant: c(0xFFB386),
    },
    ..DARK
};

/// Plain white and grey.
const PAPER: Palette = Palette {
    shell: c(0xE8E9EB),
    panel: c(0xF4F5F6),
    editor: c(0xFFFFFF),
    raised: c(0xFFFFFF),
    hover: c(0xE1E3E6),
    line: c(0xC9CCD1),
    line_soft: c(0xDBDDE1),
    text: c(0x1F2328),
    muted: c(0x565D66),
    faint: c(0x636A73),
    select: c(0xC5DCF8),
    select_soft: c(0xDCE9FA),
    caret_line: c(0xF3F6FA),
    indicator: c(0x1F6FD0),
    line_number: c(0x6B727B),
    link: c(0x1A5FB4),
    syntax: Syntax {
        plain: c(0x1F2328),
        punct: c(0x565D66),
        keyword: c(0x8A2BB0),
        string: c(0x1E7034),
        type_name: c(0x0F6A85),
        number: c(0xA5480F),
        comment: c(0x69717B),
        function: c(0x1B56B5),
        constant: c(0xA62255),
    },
    ..LIGHT
};

/// High contrast: black and white with bright outlines.
const CONTRAST: Palette = Palette {
    shell: c(0x000000),
    panel: c(0x000000),
    editor: c(0x000000),
    raised: c(0x000000),
    hover: c(0x26343A),
    line: c(0x6FC3DF),
    line_soft: c(0x6FC3DF),
    text: c(0xFFFFFF),
    muted: c(0xE4E4E4),
    faint: c(0xFFFFFF),
    select: c(0x0B4A78),
    select_soft: c(0x08395D),
    caret_line: c(0x14191B),
    indicator: c(0xF38518),
    line_number: c(0xD0D0D0),
    caret: c(0xFFFFFF),
    link: c(0x4DB2FF),
    ok: c(0x6CF0B5),
    warn: c(0xFFD54A),
    error: c(0xFF9E94),
    modified: c(0xFFD54A),
    modified_text: c(0xFFD54A),
    added: c(0x5BE0B0),
    added_text: c(0x6CF0B5),
    removed: c(0xC9CED4),
    syntax: Syntax {
        plain: c(0xFFFFFF),
        punct: c(0xFFFFFF),
        keyword: c(0x7CB9FF),
        string: c(0xF5A87F),
        type_name: c(0x5FE0C4),
        number: c(0xCBEBB4),
        comment: c(0x8FD56F),
        function: c(0xF5F0A8),
        constant: c(0x7FD8FF),
    },
};

/// Text colours that go with any theme.
pub struct TextColors {
    pub name: &'static str,
    dark: Syntax,
    /// For light themes; the dark ones, darkened, when there are none.
    light: Option<Syntax>,
}

impl TextColors {
    /// The colours for code on `editor`, each moved as little as needed to stay readable there.
    pub fn on(&self, editor: Color32) -> Syntax {
        let mut syntax = match self.light {
            Some(light) if !crate::is_dark(editor) => light,
            _ => self.dark,
        };
        for (_, _, color) in syntax.colors_mut() {
            *color = readable(*color, editor);
        }
        syntax
    }
}

/// In the order of [`Syntax`]'s fields.
const fn set(colors: [u32; 9]) -> Syntax {
    let [plain, punct, keyword, string, type_name, number, comment, function, constant] = colors;
    Syntax {
        plain: c(plain),
        punct: c(punct),
        keyword: c(keyword),
        string: c(string),
        type_name: c(type_name),
        number: c(number),
        comment: c(comment),
        function: c(function),
        constant: c(constant),
    }
}

pub const TEXT_COLORS: [TextColors; 9] = [
    TextColors {
        name: "Studio",
        dark: set([0x9CDCFE, 0xD4D4D4, 0x569CD6, 0xCE9178, 0x4EC9B0, 0xB5CEA8, 0x6A9955, 0xDCDCAA, 0x4FC1FF]),
        light: Some(set([0x001080, 0x3B3B3B, 0x0000FF, 0xA31515, 0x267F99, 0x098658, 0x008000, 0x795E26, 0x0070C1])),
    },
    TextColors {
        name: "Workshop",
        dark: set([0xBCBEC4, 0xBCBEC4, 0xCF8E6D, 0x6AAB73, 0xBCBEC4, 0x2AACB8, 0x7A7E85, 0x56A8F5, 0xC77DBB]),
        light: Some(set([0x080808, 0x080808, 0x0033B3, 0x067D17, 0x080808, 0x1750EB, 0x8C8C8C, 0x00627A, 0x871094])),
    },
    TextColors {
        name: "Harbour",
        dark: set([0xE6EDF3, 0xE6EDF3, 0xFF7B72, 0xA5D6FF, 0xFFA657, 0x79C0FF, 0x8B949E, 0xD2A8FF, 0x79C0FF]),
        light: Some(set([0x1F2328, 0x1F2328, 0xCF222E, 0x0A3069, 0x953800, 0x0550AE, 0x6E7781, 0x8250DF, 0x0550AE])),
    },
    TextColors {
        name: "Orbit",
        dark: set([0xABB2BF, 0xABB2BF, 0xC678DD, 0x98C379, 0xE5C07B, 0xD19A66, 0x7F848E, 0x61AFEF, 0x56B6C2]),
        light: Some(set([0x383A42, 0x383A42, 0xA626A4, 0x50A14F, 0xC18401, 0x986801, 0xA0A1A7, 0x4078F2, 0x0184BC])),
    },
    TextColors {
        name: "Neon",
        dark: set([0xF8F8F2, 0xF8F8F2, 0xF92672, 0xE6DB74, 0x66D9EF, 0xAE81FF, 0x88846F, 0xA6E22E, 0xAE81FF]),
        light: None,
    },
    TextColors {
        name: "Twilight",
        dark: set([0xF8F8F2, 0xF8F8F2, 0xFF79C6, 0xF1FA8C, 0x8BE9FD, 0xBD93F9, 0x6272A4, 0x50FA7B, 0xBD93F9]),
        light: None,
    },
    TextColors {
        name: "Frost",
        dark: set([0xD8DEE9, 0xECEFF4, 0x81A1C1, 0xA3BE8C, 0x8FBCBB, 0xB48EAD, 0x7B88A1, 0x88C0D0, 0xD08770]),
        light: None,
    },
    TextColors {
        name: "Sunlit",
        dark: set([0x93A1A1, 0x839496, 0x859900, 0x2AA198, 0xB58900, 0xD33682, 0x657B83, 0x268BD2, 0xCB4B16]),
        light: None,
    },
    TextColors {
        name: "Mono",
        dark: set([0xC8C8C8, 0x9A9A9A, 0xFFFFFF, 0xB0B0B0, 0xE4E4E4, 0xD0D0D0, 0x808080, 0xF2F2F2, 0xDADADA]),
        light: Some(set([0x3A3A3A, 0x666666, 0x000000, 0x555555, 0x1E1E1E, 0x333333, 0x757575, 0x101010, 0x2A2A2A])),
    },
];
