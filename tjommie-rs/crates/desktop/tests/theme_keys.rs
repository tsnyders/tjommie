//! The theme files (spec Phase 0): every theme has Aegis's key set, and `Theme` reads Aegis exactly.
// Tests may unwrap (Phase 3 plan T0.4); clippy.toml covers #[test] functions, this covers the helpers.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::Path;

use desktop::theme::{AEGIS, KILN, LiquidSet, Palette, Recipe, Shadow, Theme};

/// Every leaf path of a JSON document. Objects are walked; anything else, arrays included, is a leaf.
fn leaves(value: &serde_json::Value, path: &str, out: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                let child_path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                leaves(child, &child_path, out);
            }
        }
        _ => {
            out.insert(path.to_owned());
        }
    }
}

fn key_set(text: &str) -> BTreeSet<String> {
    let value: serde_json::Value = serde_json::from_str(text).unwrap();
    let mut out = BTreeSet::new();
    leaves(&value, "", &mut out);
    out
}

#[test]
fn every_theme_has_the_aegis_key_set() {
    let aegis = key_set(AEGIS);
    let themes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../design/themes");
    let mut checked = 0;
    for entry in std::fs::read_dir(&themes).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let theme = key_set(&std::fs::read_to_string(&path).unwrap());
            assert_eq!(
                theme,
                aegis,
                "{} has a different key set from aegis.json",
                path.display()
            );
            checked += 1;
        }
    }
    assert!(checked >= 1, "no theme files in {}", themes.display());
}

#[test]
fn theme_reads_aegis_and_refuses_unknown_keys() {
    if let Err(error) = Theme::aegis() {
        panic!("aegis.json does not match Theme: {error}");
    }
    let mut extra: serde_json::Value = serde_json::from_str(AEGIS).unwrap();
    extra["motion"]["spring"]["calm"]["mass"] = 1.into();
    assert!(
        serde_json::from_value::<Theme>(extra).is_err(),
        "an unknown key was accepted"
    );
}

#[test]
fn theme_reads_kiln_and_refuses_unknown_keys() {
    if let Err(error) = Theme::kiln() {
        panic!("kiln.json does not match Theme: {error}");
    }
    let mut extra: serde_json::Value = serde_json::from_str(KILN).unwrap();
    extra["color"]["light"]["glass"]["glow"] = "#FFFFFF".into();
    assert!(
        serde_json::from_value::<Theme>(extra).is_err(),
        "an unknown key was accepted"
    );
}

/// Plan Track K: Kiln's glass reads with its alpha (`#RRGGBBAA`), and the fills that replace it when macOS asks for less
/// transparency are solid.
#[test]
fn kilns_glass_is_translucent_and_its_solid_fills_are_solid() {
    let kiln = Theme::kiln().unwrap();
    for (mode, palette, solid) in [
        ("light", &kiln.color.light, &kiln.reduce_transparency.light),
        ("dark", &kiln.color.dark, &kiln.reduce_transparency.dark),
    ] {
        for (role, fill) in [
            ("surface.frame", palette.surface.frame),
            ("surface.paper", palette.surface.paper),
            ("glass.selection", palette.glass.selection),
        ] {
            assert!(fill.a < 1.0, "{mode} {role} is glass: {fill:?}");
        }
        let surface = &solid.surface;
        for fill in [
            surface.background,
            surface.paper,
            surface.card,
            surface.frame,
            surface.panel,
            surface.raised,
            solid.glass.frame_need,
            solid.glass.frame_inactive,
        ] {
            assert!(fill.a >= 1.0, "{mode} solid fill {fill:?} is not solid");
        }
    }
}

/// Aegis has Kiln's roles too, in its own colours: with transparency reduced it looks exactly as it did.
#[test]
fn aegis_looks_the_same_when_transparency_is_reduced() {
    let aegis = Theme::aegis().unwrap();
    assert_eq!(
        aegis
            .color
            .light
            .clone()
            .solid(&aegis.reduce_transparency.light),
        aegis.color.light
    );
    assert_eq!(
        aegis
            .color
            .dark
            .clone()
            .solid(&aegis.reduce_transparency.dark),
        aegis.color.dark
    );
}

#[test]
fn calm_spring_is_stiffness_260_and_damping_ratio_1() {
    let calm = Theme::aegis().unwrap().motion.spring.calm;
    assert_eq!((calm.stiffness, calm.damping_ratio), (260.0, 1.0));
}

/// Plan 0.7.P1 (theme lockstep, §2 rule 4): the Mac point scale (M2.M1) is folded into BOTH themes from the same
/// design file, with the same roles as type.desktop, so theme.rs's Typography reads it. Its body is 14/21 here;
/// style.rs swaps the body line height to 22/20 by density.
#[test]
fn both_themes_carry_the_mac_type_scale_in_lockstep() {
    for (name, text) in [("aegis", AEGIS), ("kiln", KILN)] {
        let value: serde_json::Value = serde_json::from_str(text).unwrap();
        let mac = &value["type"]["mac"];
        assert!(mac.is_object(), "{name} has no type.mac");
        let desktop = value["type"]["desktop"].as_object().unwrap();
        let roles: BTreeSet<_> = mac.as_object().unwrap().keys().collect();
        assert_eq!(
            roles,
            desktop.keys().collect::<BTreeSet<_>>(),
            "{name} type.mac roles differ from type.desktop"
        );
        for (role, style) in mac.as_object().unwrap() {
            let fields = style.as_object().unwrap();
            assert_eq!(fields.len(), 6, "{name} type.mac.{role} shape");
            for field in [
                "font",
                "weight",
                "size",
                "lineHeight",
                "letterSpacingEm",
                "widthPercent",
            ] {
                assert!(
                    fields.contains_key(field),
                    "{name} type.mac.{role} lacks {field}"
                );
            }
        }
        assert_eq!(
            mac["body"]["size"].as_f64(),
            Some(14.0),
            "{name} type.mac.body size"
        );
        assert_eq!(
            mac["body"]["lineHeight"].as_f64(),
            Some(21.0),
            "{name} type.mac.body lineHeight"
        );
    }
    // Theme reads both with the mac field now (deny_unknown_fields keeps the JSON and struct in lockstep).
    assert!(Theme::aegis().is_ok(), "aegis.json does not match Theme");
    assert!(Theme::kiln().is_ok(), "kiln.json does not match Theme");
}

/// WCAG 2's relative luminance of an opaque colour.
fn luminance(color: gpui::Rgba) -> f32 {
    let channel = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

fn contrast(a: gpui::Rgba, b: gpui::Rgba) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// M5 review M7: the danger text clears 4.5:1 on every surface it sits on (the Danger pill at rest and on hover, an
/// agent card's problem line, the connection screen's and the browser panel's errors on the panel, and the Logins
/// window's alerts on paper), in both modes.
#[test]
fn danger_text_clears_4_5_to_1_where_it_sits() {
    let theme = Theme::aegis().unwrap();
    for (mode, palette) in [("light", &theme.color.light), ("dark", &theme.color.dark)] {
        for (name, surface) in [
            ("surface.sunk", palette.surface.sunk),
            ("state.sunkHover", palette.state.sunk_hover),
            ("surface.raised", palette.surface.raised),
            ("surface.panel", palette.surface.panel),
            ("surface.paper", palette.surface.paper),
        ] {
            let ratio = contrast(palette.danger.text, surface);
            assert!(ratio >= 4.5, "{mode} danger.text on {name} is {ratio:.2}:1");
        }
    }
}

/// `top` laid over the opaque `under`, blended in sRGB as a browser does.
fn over(top: gpui::Rgba, under: gpui::Rgba) -> gpui::Rgba {
    let a = top.a;
    gpui::Rgba {
        r: top.r * a + under.r * (1. - a),
        g: top.g * a + under.g * (1. - a),
        b: top.b * a + under.b * (1. - a),
        a: 1.,
    }
}

/// A colour by its role's path (`surface.frame`): the roles Kiln's contrast rows name.
fn role(palette: &Palette, path: &str) -> Option<gpui::Rgba> {
    Some(match path {
        "text.primary" => palette.text.primary,
        "text.secondary" => palette.text.secondary,
        "text.tertiary" => palette.text.tertiary,
        "icon.base" => palette.icon.base,
        "icon.muted" => palette.icon.muted,
        "accent.marker" => palette.accent.marker,
        "accent.meter" => palette.accent.meter,
        "ink.mid" => palette.ink.mid,
        "accent.text" => palette.accent.text,
        "accent.tint" => palette.accent.tint,
        "surface.frame" => palette.surface.frame,
        "surface.paper" => palette.surface.paper,
        "surface.raised" => palette.surface.raised,
        "surface.sunk" => palette.surface.sunk,
        "surface.panel" => palette.surface.panel,
        "state.sunkHover" => palette.state.sunk_hover,
        "state.hover" => palette.state.hover,
        "state.pressed" => palette.state.pressed,
        "state.focus" => palette.state.focus,
        "state.panelHover" => palette.state.panel_hover,
        "danger.text" => palette.danger.text,
        "glass.selection" => palette.glass.selection,
        "glass.frameNeed" => palette.glass.frame_need,
        "glass.frameInactive" => palette.glass.frame_inactive,
        _ => return None,
    })
}

const WHITE: gpui::Rgba = gpui::Rgba {
    r: 1.,
    g: 1.,
    b: 1.,
    a: 1.,
};
const BLACK: gpui::Rgba = gpui::Rgba {
    r: 0.,
    g: 0.,
    b: 0.,
    a: 1.,
};

/// The worst contrast of `text` on `layers` (bottom first) laid over any wallpaper: every blurred wallpaper lies between
/// pure white and pure black. An opaque bottom layer hides the wallpaper, so Aegis gets its plain contrast.
fn worst(palette: &Palette, text: &str, layers: &[&str]) -> f32 {
    let label = text;
    let text = role(palette, text).unwrap();
    let unders = [WHITE, BLACK].map(|backdrop| {
        layers.iter().fold(backdrop, |under, layer| {
            over(role(palette, layer).unwrap(), under)
        })
    });
    // The ends bound every wallpaper between them only while the text stays lighter, or darker, than both (Track K
    // review M5): a text between the two composites could fail on a mid-grey wallpaper that neither end shows.
    let [lighter_than_white, lighter_than_black] =
        unders.map(|under| luminance(over(text, under)) > luminance(under));
    assert_eq!(
        lighter_than_white, lighter_than_black,
        "{label} on {layers:?} sits between its white and black composites"
    );
    unders
        .into_iter()
        .map(|under| contrast(over(text, under), under))
        .fold(f32::INFINITY, f32::min)
}

/// Where the app draws text (and icons) on the theme's fills, bottom first (Track K reviews I1 and N1): the danger text
/// on the panel (the connection screen's, the composer's and the file previews' errors), on an agent card and on the
/// Danger pill; the sidebar straight on the frame, hovered (and the PC switcher while its menu is open) and selected;
/// rows, buttons, menu items and cards on the panel, hovered; the composer's chip; and the Logins window, its paper on
/// the frame. Text needs 4.5:1, icons and the Recents rows' marks 3:1. Every row starts on the frame: the test lays it
/// on each of [`FRAMES`]. A selected sidebar row is filled with `glass.selection` (plan 0.7.K0.2; Aegis's is its
/// `surface.raised`); the PC's initial keeps its raised face.
const WHERE_TEXT_SITS: [(&str, &str, &[&str], f32); 25] = [
    (
        "Errors on the panel",
        "danger.text",
        &["surface.frame", "surface.panel"],
        4.5,
    ),
    (
        "An agent card's problem line",
        "danger.text",
        &["surface.frame", "surface.panel", "surface.raised"],
        4.5,
    ),
    (
        "The Danger pill",
        "danger.text",
        &["surface.frame", "surface.panel", "surface.sunk"],
        4.5,
    ),
    (
        "The Danger pill, hovered",
        "danger.text",
        &["surface.frame", "surface.panel", "state.sunkHover"],
        4.5,
    ),
    (
        "The sidebar's Recents label and a PC's via line",
        "text.tertiary",
        &["surface.frame"],
        4.5,
    ),
    (
        "The via line, its PC hovered or its menu open",
        "text.tertiary",
        &["surface.frame", "state.hover"],
        4.5,
    ),
    (
        "View all, hovered",
        "text.secondary",
        &["surface.frame", "state.hover"],
        4.5,
    ),
    (
        "A sidebar row or the PC's name, hovered",
        "text.primary",
        &["surface.frame", "state.hover"],
        4.5,
    ),
    (
        "The selected sidebar row",
        "text.primary",
        &["surface.frame", "glass.selection"],
        4.5,
    ),
    (
        "The PC's initial on its face",
        "text.primary",
        &["surface.frame", "surface.raised"],
        4.5,
    ),
    (
        "A sidebar row's icon, hovered",
        "icon.base",
        &["surface.frame", "state.hover"],
        3.,
    ),
    (
        "A sidebar row's icon, selected",
        "icon.base",
        &["surface.frame", "glass.selection"],
        3.,
    ),
    (
        "A Recents row's mark, hovered",
        "text.tertiary",
        &["surface.frame", "state.hover"],
        3.,
    ),
    (
        "A Recents row's mark, selected",
        "text.tertiary",
        &["surface.frame", "glass.selection"],
        3.,
    ),
    (
        "A row or button on the panel, hovered",
        "text.primary",
        &["surface.frame", "surface.panel", "state.hover"],
        4.5,
    ),
    (
        "Its label, hovered",
        "text.secondary",
        &["surface.frame", "surface.panel", "state.hover"],
        4.5,
    ),
    (
        "Its note, hovered",
        "text.tertiary",
        &["surface.frame", "surface.panel", "state.hover"],
        4.5,
    ),
    (
        "A menu item or an agent card, hovered",
        "text.primary",
        &[
            "surface.frame",
            "surface.panel",
            "surface.raised",
            "state.hover",
        ],
        4.5,
    ),
    (
        "Its label, hovered",
        "text.secondary",
        &[
            "surface.frame",
            "surface.panel",
            "surface.raised",
            "state.hover",
        ],
        4.5,
    ),
    (
        "Its note or shortcut, hovered",
        "text.tertiary",
        &[
            "surface.frame",
            "surface.panel",
            "surface.raised",
            "state.hover",
        ],
        4.5,
    ),
    (
        "The composer's chip, hovered or open",
        "text.primary",
        &[
            "surface.frame",
            "surface.panel",
            "surface.raised",
            "state.panelHover",
        ],
        4.5,
    ),
    (
        "The Logins window's alerts",
        "danger.text",
        &["surface.frame", "surface.paper"],
        4.5,
    ),
    (
        "The Logins window's description",
        "text.secondary",
        &["surface.frame", "surface.paper"],
        4.5,
    ),
    (
        "The Logins window's footnote",
        "text.tertiary",
        &["surface.frame", "surface.paper"],
        4.5,
    ),
    (
        "A mention in your own room post",
        "accent.text",
        &["surface.frame", "surface.panel", "surface.sunk"],
        4.5,
    ),
];

/// The needs-you dot, the one sign on a sidebar row that an agent waits for you, so 3:1 (Track K re-review 2, I1): on the
/// frame, on a hovered row and on the selected one. Kiln only: Aegis's light dot on a hovered row is 2.96:1, the look
/// Windows ships, which this lane doesn't change (noted in the report).
const WHERE_KILNS_DOT_SITS: [(&str, &str, &[&str], f32); 3] = [
    (
        "The needs-you dot on the frame",
        "accent.marker",
        &["surface.frame"],
        3.,
    ),
    (
        "The needs-you dot on a hovered row",
        "accent.marker",
        &["surface.frame", "state.hover"],
        3.,
    ),
    (
        "The needs-you dot on the selected row",
        "accent.marker",
        &["surface.frame", "glass.selection"],
        3.,
    ),
];

/// The frames the shell paints under everything (plan 0.7.K0.2): the resting frame, the frame warmed while an agent
/// needs you, and an inactive window's. Aegis passes its one frame through all three.
const FRAMES: [&str; 3] = ["surface.frame", "glass.frameNeed", "glass.frameInactive"];

/// Track K reviews I1 and N1, re-review 2 I1, and plan 0.7.K0.2's must-do: in every theme, light and dark, on glass and
/// on the solid fills, on each frame the shell paints, the text the app draws clears AA over any wallpaper, and so does
/// Kiln's needs-you dot. Every row under its minimum is named, not only the first.
#[test]
fn every_theme_clears_aa_where_the_app_draws_text() {
    let mut under = Vec::new();
    for (name, theme) in [
        ("aegis", Theme::aegis().unwrap()),
        ("kiln", Theme::kiln().unwrap()),
    ] {
        for (mode, colours, fills) in [
            (
                "light",
                &theme.color.light,
                &theme.reduce_transparency.light,
            ),
            ("dark", &theme.color.dark, &theme.reduce_transparency.dark),
        ] {
            let solid = colours.clone().solid(fills);
            let dots = WHERE_KILNS_DOT_SITS.iter().filter(|_| name == "kiln");
            let rows: Vec<_> = WHERE_TEXT_SITS.iter().chain(dots).collect();
            for (fill, palette) in [("glass", colours), ("solid", &solid)] {
                for frame in FRAMES {
                    for &&(label, text, layers, min) in &rows {
                        assert_eq!(layers[0], "surface.frame", "{label} starts on the frame");
                        let mut on = layers.to_vec();
                        on[0] = frame;
                        let ratio = worst(palette, text, &on);
                        if ratio < min {
                            under.push(format!(
                                "{name} {mode} {fill}, on {frame}: {label} is {ratio:.2}:1, under {min}:1"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(
        under.is_empty(),
        "{} drawn rows are under AA:\n{}",
        under.len(),
        under.join("\n")
    );
}

/// Where a meter's track sits, bottom first: on a card on the panel (Usage, Accounts), and on the panel.
const WHERE_A_METER_SITS: [&[&str]; 2] = [
    &[
        "surface.frame",
        "surface.panel",
        "surface.raised",
        "surface.sunk",
    ],
    &["surface.frame", "surface.panel", "surface.sunk"],
];

/// A meter (`ui/settings/usage.rs`) fills its used share with `ink.mid`, and with `accent.meter` once it is near full.
/// In Kiln the two fills are 3:1 apart and each is 3:1 from the track (WCAG 1.4.11, non-text), in light and dark, on
/// glass and on the solid fills, on every frame the shell paints, over any wallpaper. Aegis passes its marker through
/// `accent.meter`, so Windows draws the bar 0.7.0 drew.
#[test]
fn kilns_meter_tells_near_full_from_normal() {
    let aegis = Theme::aegis().unwrap();
    for palette in [&aegis.color.light, &aegis.color.dark] {
        assert_eq!(
            palette.accent.meter, palette.accent.marker,
            "Aegis's near-full bar is its marker"
        );
    }
    let kiln = Theme::kiln().unwrap();
    let mut under = Vec::new();
    for (mode, colours, fills) in [
        ("light", &kiln.color.light, &kiln.reduce_transparency.light),
        ("dark", &kiln.color.dark, &kiln.reduce_transparency.dark),
    ] {
        let solid = colours.clone().solid(fills);
        for (fill, palette) in [("glass", colours), ("solid", &solid)] {
            let (near, normal) = (palette.accent.meter, palette.ink.mid);
            let apart = contrast(near, normal);
            if apart < 3. {
                under.push(format!(
                    "{mode} {fill}: a near-full bar against a normal one is {apart:.2}:1"
                ));
            }
            for frame in FRAMES {
                for layers in WHERE_A_METER_SITS {
                    let mut on = layers.to_vec();
                    on[0] = frame;
                    let tracks = [WHITE, BLACK].map(|backdrop| {
                        on.iter().fold(backdrop, |under, layer| {
                            over(role(palette, layer).unwrap(), under)
                        })
                    });
                    for (bar, fill_of) in [(near, "near-full"), (normal, "normal")] {
                        // The two ends bound every wallpaper only while the bar is lighter, or darker, than the track
                        // over both (as `worst` holds for text): a bar between them could vanish on a mid-grey one.
                        let [over_white, over_black] =
                            tracks.map(|track| luminance(bar) > luminance(track));
                        if over_white != over_black {
                            under.push(format!(
                                "{mode} {fill}, on {on:?}: the {fill_of} bar sits between its track's white and black ends"
                            ));
                        }
                        for (track, wallpaper) in tracks.into_iter().zip(["white", "black"]) {
                            let ratio = contrast(bar, track);
                            if ratio < 3. {
                                under.push(format!(
                                    "{mode} {fill}, on {on:?} over {wallpaper}: the {fill_of} bar is {ratio:.2}:1 on its track"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        under.is_empty(),
        "{} meter fills are under 3:1:\n{}",
        under.len(),
        under.join("\n")
    );
}

/// Plan Track K, TK.4: every contrast row of `design/macos/glass/kiln-tokens.json` holds in Kiln as the app draws it, in
/// light and dark, on glass and on the solid fills. A row's fills are laid in order over the worst backdrops a blurred
/// wallpaper can give, pure white and pure black, and its text over them: text clears 4.5:1 and icons and markers 3:1,
/// at the ratio the design worked out to within 1 % (the design blended exact alphas, such as 0.72; the theme file holds
/// them in 8 bits, `B8` being 0.7216, which moves a ratio by up to 0.6 %).
#[test]
fn kiln_clears_wcag_aa_over_any_wallpaper() {
    let tokens =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../design/macos/glass/kiln-tokens.json");
    let tokens: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(tokens).unwrap()).unwrap();
    let rows = tokens["contrast"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 33);
    let kiln = Theme::kiln().unwrap();
    let mut checked = 0;
    for (mode, glass, fills) in [
        ("light", &kiln.color.light, &kiln.reduce_transparency.light),
        ("dark", &kiln.color.dark, &kiln.reduce_transparency.dark),
    ] {
        let solid = glass.clone().solid(fills);
        for (fill, palette, column) in [
            ("glass", glass, mode.to_owned()),
            ("solid", &solid, format!("{mode}Solid")),
        ] {
            for row in rows {
                let label = row["label"].as_str().unwrap();
                let layers: Vec<&str> = row["on"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|layer| layer.as_str().unwrap())
                    .collect();
                let worst = worst(palette, row["text"].as_str().unwrap(), &layers);
                let min = row["min"].as_f64().unwrap() as f32;
                let designed = row[column.as_str()].as_f64().unwrap() as f32;
                assert!(
                    worst >= min,
                    "{label}, {mode} {fill}: {worst:.2}:1 is under {min}:1"
                );
                assert!(
                    (worst - designed).abs() <= designed * 0.01,
                    "{label}, {mode} {fill}: {worst:.2}:1, the design has {designed}:1"
                );
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 132);

    // The design's pairs: two opaque fills that must tell apart (a near-full meter beside a normal one).
    let pairs = tokens["contrast"]["pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 1);
    for pair in pairs {
        let label = pair["label"].as_str().unwrap();
        let min = pair["min"].as_f64().unwrap() as f32;
        for (mode, palette) in [("light", &kiln.color.light), ("dark", &kiln.color.dark)] {
            let [a, b] =
                ["a", "b"].map(|side| role(palette, pair[side].as_str().unwrap()).unwrap());
            let (apart, designed) = (contrast(a, b), pair[mode].as_f64().unwrap() as f32);
            assert!(
                apart >= min,
                "{label}, {mode}: {apart:.2}:1 is under {min}:1"
            );
            assert!(
                (apart - designed).abs() <= designed * 0.01,
                "{label}, {mode}: {apart:.2}:1, the design has {designed}:1"
            );
        }
    }
}

/// A colour as the theme files write it: `#RRGGBB`, or `#RRGGBBAA` when translucent.
fn hex(color: gpui::Rgba) -> String {
    let byte = |channel: f32| (channel * 255.).round() as u8;
    let (r, g, b, a) = (byte(color.r), byte(color.g), byte(color.b), byte(color.a));
    if a == 255 {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

/// A recipe as the design's Recipes tab writes one: its stops, border and content, and its shadows as x y blur spread
/// colour.
fn said(name: &str, recipe: &Recipe) -> String {
    let stops = |stops: [gpui::Rgba; 2]| format!("{} {}", hex(stops[0]), hex(stops[1]));
    let shadows = |layers: &[Shadow]| {
        if layers.is_empty() {
            return "none".to_owned();
        }
        layers
            .iter()
            .map(|layer| {
                format!(
                    "{} {} {} {} {}",
                    layer.x,
                    layer.y,
                    layer.blur,
                    layer.spread,
                    hex(layer.color)
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "{name}: fill {}; hover {}; pressed {}; border {}; content {}; inset {}; drop {}; pressedDrop {}",
        stops(recipe.fill),
        stops(recipe.hover),
        stops(recipe.pressed),
        hex(recipe.border),
        hex(recipe.content),
        shadows(&recipe.inset),
        shadows(&recipe.drop),
        shadows(&recipe.pressed_drop),
    )
}

fn recipes(set: &LiquidSet) -> [(&'static str, &Recipe); 6] {
    [
        ("glass", &set.glass),
        ("float", &set.float),
        ("track", &set.track),
        ("on", &set.on),
        ("chip", &set.chip),
        ("ink", &set.ink),
    ]
}

/// Kiln's Liquid recipes in light mode, from the Recipes tab of design/macos/liquid/index.html: each rgba() there as a
/// token colour (alpha x 255, rounded half up, as every Kiln token is). Dark glass hovers at 17 %, not the first
/// design's 18 %: see `kilns_liquid_controls_clear_aa_over_any_wallpaper`.
const KILN_LIQUID_LIGHT: [&str; 6] = [
    "glass: fill #FFFFFFB3 #FFFFFF70; hover #FFFFFFD6 #FFFFFF94; pressed #FFFFFF7A #FFFFFF52; border #46321A1F; content #4A4339; inset 0 1 0 0 #FFFFFFE6, 0 -1 0 0 #FFFFFF4D; drop 0 1 2 0 #3C2C141A, 0 4 12 -4 #3C2C1429; pressedDrop 0 1 1 0 #3C2C1414",
    "float: fill #FFFFFFEB #FFFFFFCC; hover #FFFFFFFA #FFFFFFE0; pressed #FFFFFFCC #FFFFFFAD; border #46321A24; content #4A4339; inset 0 1 0 0 #FFFFFF, 0 -1 0 0 #FFFFFF66; drop 0 1 2 0 #3C2C141F, 0 6 16 -4 #3C2C1438; pressedDrop 0 1 1 0 #3C2C141A",
    "track: fill #46321A17 #46321A0D; hover #46321A17 #46321A0D; pressed #46321A17 #46321A0D; border #00000000; content #40392F; inset 0 1 2 0 #46321A1A, 0 -1 0 0 #FFFFFF8C; drop none; pressedDrop none",
    "on: fill #FFFFFF #FAF6EE; hover #FFFFFF #FAF6EE; pressed #F6F1E8 #F0EADF; border #46321A1A; content #1F1B15; inset 0 1 0 0 #FFFFFF; drop 0 1 2 0 #3C2C141F, 0 2 6 -1 #3C2C1424; pressedDrop 0 1 1 0 #3C2C141A",
    "chip: fill #46321A12 #46321A12; hover #46321A1C #46321A1C; pressed #46321A24 #46321A24; border #00000000; content #40392F; inset none; drop none; pressedDrop none",
    "ink: fill #2A2B2E #141517; hover #36373B #1E1F22; pressed #141517 #0C0D0E; border #00000000; content #F2F2EF; inset 0 1 0 0 #FFFFFF2E; drop 0 1 2 0 #3C2C1433, 0 4 10 -3 #3C2C144D; pressedDrop 0 1 1 0 #3C2C1433",
];

const KILN_LIQUID_DARK: [&str; 6] = [
    "glass: fill #FFF0D721 #FFF0D712; hover #FFF0D72B #FFF0D71C; pressed #FFF0D717 #FFF0D70D; border #FFF0D71A; content #D3CABC; inset 0 1 0 0 #FFF0D742, 0 -1 0 0 #FFF0D714; drop 0 1 2 0 #00000047, 0 4 12 -4 #00000066; pressedDrop 0 1 1 0 #0000003D",
    "float: fill #423A2EF0 #362F25F0; hover #4A4134F0 #3D352AF0; pressed #383127F0 #2E281FF0; border #FFF0D71F; content #D3CABC; inset 0 1 0 0 #FFF0D73D, 0 -1 0 0 #FFF0D70F; drop 0 1 2 0 #00000059, 0 6 16 -4 #00000080; pressedDrop 0 1 1 0 #0000004D",
    "track: fill #FFF0D71A #FFF0D70F; hover #FFF0D71A #FFF0D70F; pressed #FFF0D71A #FFF0D70F; border #FFF0D714; content #DAD2C5; inset 0 1 0 0 #FFF0D72E, 0 -1 0 0 #00000033; drop none; pressedDrop none",
    "on: fill #EFE8DC #DED5C6; hover #EFE8DC #DED5C6; pressed #E2DACD #D2C9B9; border #00000000; content #141412; inset 0 1 0 0 #FFFFFF99; drop 0 1 2 0 #00000059, 0 2 6 -1 #0000004D; pressedDrop 0 1 1 0 #0000004D",
    "chip: fill #00000038 #00000038; hover #0000004D #0000004D; pressed #0000005C #0000005C; border #00000000; content #DAD2C5; inset none; drop none; pressedDrop none",
    "ink: fill #FBF7F0 #E8E1D5; hover #FFFFFF #EFE9DE; pressed #E6DFD2 #D6CEC0; border #00000000; content #141412; inset 0 1 0 0 #FFFFFFCC; drop 0 1 2 0 #00000059, 0 4 10 -3 #00000073; pressedDrop 0 1 1 0 #0000004D",
];

/// Plan 0.7.LG0: every value of every Liquid recipe, light and dark, is the design's. No ochre button: the owner chose
/// ink, and ochre stays "needs you".
#[test]
fn kilns_liquid_recipes_are_the_designs() {
    let kiln = Theme::kiln().unwrap();
    for (mode, set, expected) in [
        ("light", &kiln.liquid.light, KILN_LIQUID_LIGHT),
        ("dark", &kiln.liquid.dark, KILN_LIQUID_DARK),
    ] {
        let drawn: Vec<String> = recipes(set)
            .iter()
            .map(|(name, recipe)| said(name, recipe))
            .collect();
        assert_eq!(drawn, expected, "Kiln's {mode} recipes");
    }
    // The content on each recipe is a role of Kiln's own, so a recoloured role can't leave a control behind.
    for (set, palette) in [
        (&kiln.liquid.light, &kiln.color.light),
        (&kiln.liquid.dark, &kiln.color.dark),
    ] {
        assert_eq!(set.glass.content, palette.icon.base);
        assert_eq!(set.float.content, palette.icon.base);
        assert_eq!(set.track.content, palette.text.secondary);
        assert_eq!(set.chip.content, palette.text.secondary);
        assert_eq!(set.ink.content, palette.on.primary);
    }
    assert_eq!(kiln.liquid.light.on.content, kiln.color.light.text.primary);
    assert_eq!(kiln.liquid.dark.on.content, kiln.color.dark.on.primary);
}

/// Aegis has the recipes too (theme lockstep), filled from the controls it draws today: flat fills from its own roles,
/// no rims, and its card shadow where today's control has one. Nothing draws with them off Kiln on a Mac
/// (`style::liquid`), so this only holds that Aegis stays Aegis if something ever did.
#[test]
fn aegis_fills_the_liquid_recipes_from_the_controls_it_draws_today() {
    let aegis = Theme::aegis().unwrap();
    for (set, palette, shadow) in [
        (&aegis.liquid.light, &aegis.color.light, &aegis.shadow.light),
        (&aegis.liquid.dark, &aegis.color.dark, &aegis.shadow.dark),
    ] {
        let flat = |fill: gpui::Rgba, hover: gpui::Rgba, content: gpui::Rgba, card: bool| Recipe {
            fill: [fill, fill],
            hover: [hover, hover],
            pressed: [hover, hover],
            border: palette.surface.raised_clear,
            content,
            inset: Vec::new(),
            drop: if card {
                shadow.card.clone()
            } else {
                Vec::new()
            },
            pressed_drop: if card {
                shadow.card.clone()
            } else {
                Vec::new()
            },
        };
        let (surface, state) = (&palette.surface, &palette.state);
        assert_eq!(
            set.glass,
            flat(surface.raised_clear, state.hover, palette.icon.base, false)
        );
        assert_eq!(
            set.float,
            flat(surface.raised, surface.raised, palette.icon.base, true)
        );
        assert_eq!(
            set.track,
            flat(surface.sunk, surface.sunk, palette.text.secondary, false)
        );
        assert_eq!(
            set.on,
            flat(surface.raised, surface.raised, palette.text.primary, true)
        );
        assert_eq!(
            set.chip,
            flat(
                surface.panel,
                state.panel_hover,
                palette.text.secondary,
                false
            )
        );
        assert_eq!(
            set.ink,
            flat(
                palette.action.primary,
                palette.ink.hover,
                palette.on.primary,
                false
            )
        );
    }
}

/// A layer of a Liquid row: a palette role (one colour), or `liquid.<recipe>.<fill|hover|pressed>`, whose two gradient
/// stops are both tried.
fn stops(palette: &Palette, set: &LiquidSet, layer: &str) -> Vec<gpui::Rgba> {
    let Some(rest) = layer.strip_prefix("liquid.") else {
        return vec![role(palette, layer).unwrap()];
    };
    let (name, state) = rest.split_once('.').unwrap();
    let recipe = recipes(set)
        .into_iter()
        .find(|(recipe, _)| *recipe == name)
        .unwrap()
        .1;
    // A state the recipes don't have is a mistake in the row: it stops the test here.
    let stops = match state {
        "fill" => Some(recipe.fill),
        "hover" => Some(recipe.hover),
        "pressed" => Some(recipe.pressed),
        _ => None,
    };
    stops.unwrap().to_vec()
}

/// What a Liquid row draws: a palette role, or `liquid.<recipe>.content`.
fn content(palette: &Palette, set: &LiquidSet, what: &str) -> gpui::Rgba {
    match what.strip_prefix("liquid.") {
        Some(rest) => {
            let name = rest.strip_suffix(".content").unwrap();
            recipes(set)
                .into_iter()
                .find(|(recipe, _)| *recipe == name)
                .unwrap()
                .1
                .content
        }
        None => role(palette, what).unwrap(),
    }
}

/// The worst contrast of `text` on `layers` (bottom first) over a pure white and a pure black wallpaper, with every
/// combination of the gradients' stops (Kiln's method, as `worst`).
fn worst_liquid(palette: &Palette, set: &LiquidSet, text: &str, layers: &[&str]) -> f32 {
    let label = text;
    let text = content(palette, set, text);
    let mut unders = vec![WHITE, BLACK];
    for layer in layers {
        unders = unders
            .iter()
            .flat_map(|under| {
                stops(palette, set, layer)
                    .into_iter()
                    .map(move |stop| over(stop, *under))
            })
            .collect();
    }
    // As in `worst`: the two wallpapers bound every other only while the text is lighter, or darker, than all of them.
    let lighter: Vec<bool> = unders
        .iter()
        .map(|under| luminance(over(text, *under)) > luminance(*under))
        .collect();
    let first = lighter.first().copied();
    assert!(
        lighter.iter().all(|is| Some(*is) == first),
        "{label} on {layers:?} sits between its composites"
    );
    unders
        .into_iter()
        .map(|under| contrast(over(text, under), under))
        .fold(f32::INFINITY, f32::min)
}

/// One state of a recipe, as a layer.
macro_rules! states {
    ($label:literal, $text:literal, [$($under:literal),*], $recipe:literal, $min:literal) => {
        [
            ($label, $text, &[$($under,)* concat!("liquid.", $recipe, ".fill")] as &[&str], $min),
            (concat!($label, ", hovered"), $text, &[$($under,)* concat!("liquid.", $recipe, ".hover")], $min),
            (concat!($label, ", pressed"), $text, &[$($under,)* concat!("liquid.", $recipe, ".pressed")], $min),
        ]
    };
}

/// Every text and icon the app draws on a Liquid recipe (plan 0.7.LG1 and LG2), in each state it can be read in, as the
/// Contrast tab of design/macos/liquid/index.html lists them. The layers go on the pane (the test lays the pane on each
/// frame). A capsule's slot and a segment hover with `state.hover` over their glass and press with it twice. Text needs
/// 4.5:1; icons and the keyboard's focus ring need 3:1.
fn where_liquid_content_sits() -> Vec<(&'static str, &'static str, &'static [&'static str], f32)> {
    let mut rows = Vec::new();
    rows.extend(states!(
        "Glass icons: the header's capsule, back, +",
        "liquid.glass.content",
        [],
        "glass",
        3.
    ));
    rows.extend([
        (
            "A capsule's slot, hovered or open",
            "liquid.glass.content",
            &["liquid.glass.fill", "state.hover"] as &[&str],
            3.,
        ),
        (
            "A capsule's slot, pressed",
            "liquid.glass.content",
            &["liquid.glass.fill", "state.hover", "state.hover"],
            3.,
        ),
    ]);
    rows.extend(states!(
        "The search capsule's placeholder",
        "text.tertiary",
        [],
        "glass",
        4.5
    ));
    rows.extend(states!(
        "The search capsule's and the composer's text",
        "text.primary",
        [],
        "glass",
        4.5
    ));
    rows.extend(states!(
        "The search capsule's magnifier",
        "icon.muted",
        [],
        "glass",
        3.
    ));
    rows.extend([
        (
            "The composer's @, hovered",
            "icon.base",
            &["liquid.glass.fill", "state.hover"] as &[&str],
            3.,
        ),
        (
            "The composer's @, pressed",
            "icon.base",
            &["liquid.glass.fill", "state.hover", "state.hover"],
            3.,
        ),
        (
            "An agent's chip: its name",
            "text.primary",
            &["liquid.glass.fill"],
            4.5,
        ),
        (
            "An agent's chip: its state",
            "text.tertiary",
            &["liquid.glass.fill"],
            4.5,
        ),
    ]);
    rows.extend(states!(
        "The model chip's provider",
        "liquid.chip.content",
        ["liquid.glass.fill"],
        "chip",
        4.5
    ));
    rows.extend(states!(
        "The model chip's model",
        "text.primary",
        ["liquid.glass.fill"],
        "chip",
        4.5
    ));
    rows.extend(states!(
        "The model chip's chevron",
        "icon.muted",
        ["liquid.glass.fill"],
        "chip",
        3.
    ));
    rows.extend(states!(
        "Scroll to newest, over the thread",
        "liquid.float.content",
        [],
        "float",
        3.
    ));
    rows.extend(states!(
        "Scroll to newest, over your bubble",
        "liquid.float.content",
        ["surface.sunk"],
        "float",
        3.
    ));
    rows.extend(states!(
        "Scroll to newest, over a card",
        "liquid.float.content",
        ["surface.raised"],
        "float",
        3.
    ));
    rows.extend([
        (
            "A chosen segment, on a card",
            "liquid.on.content",
            &["surface.raised", "liquid.track.fill", "liquid.on.fill"] as &[&str],
            4.5,
        ),
        (
            "A chosen segment, on a card, pressed",
            "liquid.on.content",
            &["surface.raised", "liquid.track.fill", "liquid.on.pressed"],
            4.5,
        ),
        (
            "Another segment, on a card",
            "liquid.track.content",
            &["surface.raised", "liquid.track.fill"],
            4.5,
        ),
        (
            "Another segment, on a card, hovered",
            "liquid.track.content",
            &["surface.raised", "liquid.track.fill", "state.hover"],
            4.5,
        ),
        (
            "Another segment, on a card, pressed",
            "liquid.track.content",
            &[
                "surface.raised",
                "liquid.track.fill",
                "state.hover",
                "state.hover",
            ],
            4.5,
        ),
        (
            "A chosen segment, on the pane",
            "liquid.on.content",
            &["liquid.track.fill", "liquid.on.fill"],
            4.5,
        ),
        (
            "A chosen segment, on the pane, pressed",
            "liquid.on.content",
            &["liquid.track.fill", "liquid.on.pressed"],
            4.5,
        ),
        (
            "Another segment, on the pane",
            "liquid.track.content",
            &["liquid.track.fill"],
            4.5,
        ),
        (
            "Another segment, on the pane, hovered",
            "liquid.track.content",
            &["liquid.track.fill", "state.hover"],
            4.5,
        ),
        (
            "Another segment, on the pane, pressed",
            "liquid.track.content",
            &["liquid.track.fill", "state.hover", "state.hover"],
            4.5,
        ),
    ]);
    rows.extend(states!(
        "The round ink button's glyph",
        "liquid.ink.content",
        [],
        "ink",
        3.
    ));
    // What the app draws beyond the design's table: the same controls on a card, the keyboard's ring where it lies on
    // a recipe, and selected text in a field. A segment's ring lies on the track, 2 pt clear of its own pill: the
    // chosen option is the one the keys are on (the arrows move both), so the ring is not read against a pill.
    rows.extend(states!(
        "Glass icons on a card: a stepper's, a composer's",
        "liquid.glass.content",
        ["surface.raised"],
        "glass",
        3.
    ));
    rows.extend(states!(
        "The round ink button's glyph, on a card",
        "liquid.ink.content",
        ["surface.raised"],
        "ink",
        3.
    ));
    rows.extend([
        (
            "Keyboard focus inside a capsule's slot",
            "state.focus",
            &["liquid.glass.fill"] as &[&str],
            3.,
        ),
        (
            "Keyboard focus inside an open slot",
            "state.focus",
            &["liquid.glass.fill", "state.hover"],
            3.,
        ),
        (
            "Keyboard focus inside a pressed slot",
            "state.focus",
            &["liquid.glass.fill", "state.hover", "state.hover"],
            3.,
        ),
        (
            "Keyboard focus around a segment, on the pane",
            "state.focus",
            &["liquid.track.fill"],
            3.,
        ),
        (
            "Keyboard focus around a segment, on a card",
            "state.focus",
            &["surface.raised", "liquid.track.fill"],
            3.,
        ),
        (
            "The search capsule's selected text",
            "text.primary",
            &["liquid.glass.fill", "state.pressed"],
            4.5,
        ),
        (
            "A field's selected text",
            "text.primary",
            &["surface.raised", "state.pressed"],
            4.5,
        ),
        (
            "A field's placeholder",
            "text.tertiary",
            &["surface.raised"],
            4.5,
        ),
    ]);
    // Plan 0.7.LG2: Kiln's composer has no card, so what the card said around its field is said on the pane. A file
    // keeps 0.7.1's fill (the panel's) on the field's glass: on the chip recipe's fill, dark, "Couldn't upload" was
    // 4.37:1.
    rows.extend([
        (
            "The composer's hint and its dictation and voice lines",
            "text.secondary",
            &[] as &[&str],
            4.5,
        ),
        ("A link in one of those lines", "text.primary", &[], 4.5),
        (
            "The dot beside \"is waiting for your approval\"",
            "accent.marker",
            &[],
            3.,
        ),
        (
            "Keyboard focus around the composer's field",
            "state.focus",
            &[],
            3.,
        ),
        (
            "A file in the field: its name",
            "text.primary",
            &["liquid.glass.fill", "surface.panel"],
            4.5,
        ),
        (
            "A file in the field: how its upload is going",
            "text.secondary",
            &["liquid.glass.fill", "surface.panel"],
            4.5,
        ),
        (
            "A file in the field that couldn't upload",
            "danger.text",
            &["liquid.glass.fill", "surface.panel"],
            4.5,
        ),
        (
            "A file's icon, its Remove and its Retry",
            "icon.base",
            &["liquid.glass.fill", "surface.panel"],
            3.,
        ),
        (
            "A file's Remove or Retry, hovered",
            "icon.base",
            &["liquid.glass.fill", "surface.panel", "state.hover"],
            3.,
        ),
        // The ring around a file's Remove is as tall as its chip: the rest of it lies on the field's glass, which
        // "Keyboard focus inside a capsule's slot" reads.
        (
            "Keyboard focus around a file's Remove or Retry",
            "state.focus",
            &["liquid.glass.fill", "surface.panel"],
            3.,
        ),
        // While a file is dragged over the field its glass is the hovered one.
        (
            "A file's name, with another dragged over the field",
            "text.primary",
            &["liquid.glass.hover", "surface.panel"],
            4.5,
        ),
        (
            "How a file's upload is going, with another dragged over the field",
            "text.secondary",
            &["liquid.glass.hover", "surface.panel"],
            4.5,
        ),
        (
            "A file that couldn't upload, with another dragged over the field",
            "danger.text",
            &["liquid.glass.hover", "surface.panel"],
            4.5,
        ),
        (
            "A file's icon, with another dragged over the field",
            "icon.base",
            &["liquid.glass.hover", "surface.panel"],
            3.,
        ),
        (
            "Keyboard focus inside the model chip",
            "state.focus",
            &["liquid.glass.fill", "liquid.chip.fill"],
            3.,
        ),
        (
            "Keyboard focus inside the model chip, its menu open",
            "state.focus",
            &["liquid.glass.fill", "liquid.chip.hover"],
            3.,
        ),
    ]);
    rows
}

/// Plan 0.7.LG0 and LG1: in Kiln, light and dark, on glass and on the solid fills (Reduce transparency, Increase
/// contrast), on each frame the shell paints and on both of the pane's fills, every text and icon on a Liquid control
/// clears AA over any wallpaper, at rest, hovered and pressed. Every row under its minimum is named.
///
/// The first design's dark glass hovered at 18 %: the search capsule's magnifier was then 2.98:1 over a white wallpaper.
/// It hovers at 17 % now (design/macos/liquid/recipes.mjs).
#[test]
fn kilns_liquid_controls_clear_aa_over_any_wallpaper() {
    let kiln = Theme::kiln().unwrap();
    let rows = where_liquid_content_sits();
    assert_eq!(rows.len(), 79, "every row the app draws");
    let mut under = Vec::new();
    for (mode, colours, fills, set) in [
        (
            "light",
            &kiln.color.light,
            &kiln.reduce_transparency.light,
            &kiln.liquid.light,
        ),
        (
            "dark",
            &kiln.color.dark,
            &kiln.reduce_transparency.dark,
            &kiln.liquid.dark,
        ),
    ] {
        let solid = colours.clone().solid(fills);
        for (fill, palette) in [("glass", colours), ("solid", &solid)] {
            for frame in FRAMES {
                for pane in ["surface.paper", "surface.panel"] {
                    for &(label, text, layers, min) in &rows {
                        let mut on = vec![frame, pane];
                        on.extend_from_slice(layers);
                        let ratio = worst_liquid(palette, set, text, &on);
                        if ratio < min {
                            under.push(format!(
                                "{mode} {fill}, on {frame} and {pane}: {label} is {ratio:.2}:1, under {min}:1"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(
        under.is_empty(),
        "{} Liquid rows are under AA:\n{}",
        under.len(),
        under.join("\n")
    );
}
