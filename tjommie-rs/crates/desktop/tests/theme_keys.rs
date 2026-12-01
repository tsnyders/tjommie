//! The theme files (spec Phase 0): every theme has Aegis's key set, and `Theme` reads Aegis exactly.
// Tests may unwrap (Phase 3 plan T0.4); clippy.toml covers #[test] functions, this covers the helpers.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::Path;

use desktop::theme::{AEGIS, KILN, Palette, Theme};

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
