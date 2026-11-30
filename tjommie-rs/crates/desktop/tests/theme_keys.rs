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
        "accent.text" => palette.accent.text,
        "accent.tint" => palette.accent.tint,
        "surface.frame" => palette.surface.frame,
        "surface.paper" => palette.surface.paper,
        "surface.raised" => palette.surface.raised,
        "surface.sunk" => palette.surface.sunk,
        "glass.selection" => palette.glass.selection,
        "glass.frameNeed" => palette.glass.frame_need,
        _ => return None,
    })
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
    assert_eq!(rows.len(), 16);
    let kiln = Theme::kiln().unwrap();
    let white = gpui::Rgba {
        r: 1.,
        g: 1.,
        b: 1.,
        a: 1.,
    };
    let black = gpui::Rgba {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 1.,
    };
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
                let text = role(palette, row["text"].as_str().unwrap()).unwrap();
                let layers = row["on"].as_array().unwrap();
                let worst = [white, black]
                    .into_iter()
                    .map(|backdrop| {
                        let under = layers.iter().fold(backdrop, |under, layer| {
                            over(role(palette, layer.as_str().unwrap()).unwrap(), under)
                        });
                        contrast(over(text, under), under)
                    })
                    .fold(f32::INFINITY, f32::min);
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
    assert_eq!(checked, 64);
}
