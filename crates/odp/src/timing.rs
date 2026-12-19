//! ODF timing with Lantern attributes for options that have no direct SMIL equivalent.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use lantern_deck_model::anim::TextBuild;
use lantern_deck_model::{AnimClass, AnimStart, Animation, ShapeId, SlideId, Transition};

use crate::xml::{XmlElem, push_escaped};

pub(crate) fn write_transition(t: &Transition, out: &mut String) {
    let (kind, subtype) = match t.kind.as_str() {
        "push" | "pan" => ("pushWipe", side(&t.option)),
        "wipe" => ("barWipe", if matches!(t.option.as_str(), "u" | "d") { "topToBottom" } else { "leftToRight" }),
        "split" | "doors" => ("barnDoorWipe", if t.option.starts_with("vert") { "vertical" } else { "horizontal" }),
        "uncover" | "cover" | "reveal" => ("slideWipe", side(&t.option)),
        "dissolve" => ("dissolve", ""),
        "clock" => ("clockWipe", "clockwiseTwelve"),
        "checker" => ("checkerBoardWipe", if t.option == "vert" { "down" } else { "across" }),
        "blinds" | "randomBar" => ("blindsWipe", if t.option == "horz" { "horizontal" } else { "vertical" }),
        "shape" if t.option == "circle" => ("ellipseWipe", "circle"),
        "shape" | "zoom" => ("irisWipe", "rectangle"),
        "cut" if t.option != "throughBlack" => ("", ""),
        _ => ("fade", if t.option == "throughBlack" { "fadeOverColor" } else { "crossfade" }),
    };
    let _ = write!(out, " smil:dur=\"{}ms\" lantern:transition-kind=\"", t.duration_ms);
    push_escaped(&t.kind, out);
    out.push_str("\" lantern:transition-option=\"");
    push_escaped(&t.option, out);
    out.push('"');
    if !kind.is_empty() && !matches!(t.kind.as_str(), "none" | "") {
        let _ = write!(out, " smil:type=\"{kind}\"");
    }
    if !subtype.is_empty() && !matches!(t.kind.as_str(), "none" | "") {
        let _ = write!(out, " smil:subtype=\"{subtype}\"");
    }
    if matches!(t.kind.as_str(), "uncover")
        || (t.kind == "wipe" && matches!(t.option.as_str(), "l" | "u"))
        || (t.kind == "split" && t.option.ends_with("In"))
        || (t.kind == "clock" && t.option == "counterClockwise")
    {
        out.push_str(" smil:direction=\"reverse\"");
    }
    if let Some(after) = t.advance_after_ms {
        let mode = if t.advance_on_click { "semi-automatic" } else { "automatic" };
        let _ = write!(out, " presentation:transition-type=\"{mode}\" presentation:duration=\"PT{}.{:03}S\"", after / 1000, after % 1000);
    }
    let _ = write!(out, " lantern:advance-on-click=\"{}\"", t.advance_on_click);
}

fn side(option: &str) -> &'static str {
    match option {
        "r" | "smoothlyLeft" | "blackLeft" => "fromLeft",
        "u" => "fromBottom",
        "d" => "fromTop",
        _ => "fromRight",
    }
}

pub(crate) fn read_transition(el: &XmlElem) -> Option<Transition> {
    let raw = el.attr("smil:type").or_else(|| el.attr("presentation:transition-style"));
    if raw == Some("none") && el.attr("lantern:transition-kind").is_none() {
        return None;
    }
    let kind = el.attr("lantern:transition-kind").or_else(|| raw.map(|raw| match raw {
        "pushWipe" => "push",
        "barWipe" => "wipe",
        "barnDoorWipe" => "split",
        "slideWipe" if el.attr("smil:direction") == Some("reverse") => "uncover",
        "slideWipe" => "cover",
        "dissolve" => "dissolve",
        "clockWipe" => "clock",
        "checkerBoardWipe" => "checker",
        "blindsWipe" => "blinds",
        "irisWipe" | "ellipseWipe" => "shape",
        "none" => "none",
        _ => "fade",
    }))?;
    let reverse = el.attr("smil:direction") == Some("reverse");
    let subtype = el.attr("smil:subtype").unwrap_or_default();
    let option = el.attr("lantern:transition-option").unwrap_or_else(|| match (kind, subtype, reverse) {
        ("cover" | "uncover" | "push", "fromLeft", _) => "r",
        ("cover" | "uncover" | "push", "fromRight", _) => "l",
        ("cover" | "uncover" | "push", "fromTop", _) => "d",
        ("cover" | "uncover" | "push", "fromBottom", _) => "u",
        ("wipe", "topToBottom", false) => "d",
        ("wipe", "topToBottom", true) => "u",
        ("wipe", "leftToRight", false) => "r",
        ("wipe", "leftToRight", true) => "l",
        ("split", "vertical", false) => "vertOut",
        ("split", "vertical", true) => "vertIn",
        ("split", "horizontal", false) => "horzOut",
        ("split", "horizontal", true) => "horzIn",
        ("clock", _, true) => "counterClockwise",
        ("fade", "fadeOverColor", _) => "throughBlack",
        _ => "",
    });
    let advance_after_ms = el.attr("presentation:duration")
        .and_then(|s| duration_ms(s.strip_prefix("PT")?.strip_suffix('S')?, 1000.0));
    let advance_on_click = el.attr("lantern:advance-on-click")
        .map_or(el.attr("presentation:transition-type") != Some("automatic"), |s| s == "true");
    Some(Transition {
        kind: kind.into(),
        option: option.into(),
        advance_after_ms,
        advance_on_click,
        duration_ms: el.attr("smil:dur").and_then(parse_clock).unwrap_or(700),
        ..Default::default()
    })
}

fn duration_ms(value: &str, scale: f64) -> Option<u32> {
    let ms = value.trim().parse::<f64>().ok()? * scale;
    (ms.is_finite() && ms >= 0.0 && ms <= f64::from(u32::MAX)).then(|| ms.round() as u32)
}

fn parse_clock(value: &str) -> Option<u32> {
    let value = value.trim();
    if let Some(ms) = value.strip_suffix("ms") {
        duration_ms(ms, 1.0)
    } else {
        duration_ms(value.strip_suffix('s')?, 1000.0)
    }
}

pub(crate) fn write_animations(slide: SlideId, animations: &[Animation], targets: &HashSet<ShapeId>, out: &mut String) {
    let mut animations = animations.iter().filter(|a| targets.contains(&a.shape)).peekable();
    if animations.peek().is_none() {
        return;
    }
    out.push_str("<anim:par presentation:node-type=\"timing-root\"><anim:seq presentation:node-type=\"main-sequence\">");
    let mut previous_trigger = None;
    let mut previous_main = None;
    for (index, a) in animations.enumerate() {
        let trigger = a.trigger.filter(|id| targets.contains(id));
        // A group's shape-click trigger applies to all its children. A change of
        // trigger starts a new group, including when returning to the main sequence.
        let new_group = index == 0 || a.start == AnimStart::OnClick || trigger != previous_trigger;
        let event = if a.start == AnimStart::WithPrevious { "begin" } else { "end" };
        if new_group {
            if index > 0 {
                out.push_str("</anim:par>");
            }
            match (trigger, a.start, previous_main) {
                (Some(trigger), _, _) => {
                    let _ = write!(out, "<anim:par smil:begin=\"Shape{}.click\">", trigger.0);
                }
                (None, AnimStart::OnClick, _) => out.push_str("<anim:par smil:begin=\"next\">"),
                (None, _, Some(previous)) => {
                    let _ = write!(out, "<anim:par smil:begin=\"Effect{}_{previous}.{event}\">", slide.0);
                }
                (None, _, None) => out.push_str("<anim:par smil:begin=\"0ms\">"),
            }
        }
        let node = match a.start {
            AnimStart::OnClick => "on-click",
            AnimStart::WithPrevious => "with-previous",
            AnimStart::AfterPrevious => "after-previous",
        };
        let class = match a.class {
            AnimClass::Entrance => "entrance",
            AnimClass::Exit => "exit",
            AnimClass::Emphasis => "emphasis",
            AnimClass::Path => "motion-path",
            AnimClass::Media => "media-call",
        };
        let _ = write!(out, "<anim:par xml:id=\"Effect{}_{}\" presentation:node-type=\"{node}\" presentation:preset-class=\"{class}\"",
            slide.0, index);
        if !new_group {
            let _ = write!(out, " smil:begin=\"Effect{}_{}.{event}\"", slide.0, index - 1);
        }
        previous_trigger = trigger;
        if trigger.is_none() {
            previous_main = Some(index);
        }
        out.push_str(" lantern:effect=\"");
        push_escaped(&a.effect, out);
        out.push_str("\" lantern:option=\"");
        push_escaped(&a.option, out);
        let build = match a.text_build {
            TextBuild::AsOne => "object",
            TextBuild::ByParagraph => "paragraph",
            TextBuild::ByWord => "word",
            TextBuild::ByLetter => "letter",
        };
        let _ = write!(out, "\" lantern:text-build=\"{build}\" lantern:repeat=\"{}\"", a.repeat);
        if let Some(paragraph) = a.paragraph {
            let _ = write!(out, " lantern:paragraph=\"{paragraph}\"");
        }
        if let Some(amount) = a.amount {
            let _ = write!(out, " lantern:amount=\"{amount}\"");
        }
        let id = a.shape.0;
        let mut attrs = format!(" smil:targetElement=\"Shape{id}\" smil:dur=\"{}ms\"", a.duration_ms);
        let _ = write!(attrs, " smil:begin=\"{}ms\"", a.delay_ms);
        let fill = if a.rewind { "remove" } else { "hold" };
        let _ = write!(attrs, " smil:fill=\"{fill}\" smil:autoReverse=\"{}\"", a.auto_reverse);
        match a.repeat {
            u32::MAX => attrs.push_str(" smil:repeatCount=\"indefinite\""),
            0 | 1 => {}
            n => { let _ = write!(attrs, " smil:repeatCount=\"{n}\""); }
        }
        out.push('>');
        match (a.class, a.effect.as_str(), a.path.as_deref()) {
            (AnimClass::Path, _, Some(path)) => {
                let _ = write!(out, "<anim:animateMotion{attrs} svg:path=\"");
                // The model permits the presentation format's trailing end marker.
                push_escaped(path.trim_end().trim_end_matches(['E', 'e']).trim_end(), out);
                out.push_str("\" lantern:path=\"");
                push_escaped(path, out);
                out.push_str("\"/>");
            }
            (AnimClass::Emphasis, "spin", _) => {
                let angle = a.amount.unwrap_or(360.0);
                let _ = write!(out, "<anim:animateTransform{attrs} smil:attributeName=\"transform\" svg:type=\"rotate\" smil:by=\"{angle}\"/>");
            }
            (AnimClass::Entrance | AnimClass::Exit, "appear" | "disappear", _) => {
                let visible = if a.class == AnimClass::Exit { "hidden" } else { "visible" };
                let _ = write!(out, "<anim:set{attrs} smil:attributeName=\"visibility\" smil:to=\"{visible}\"/>");
            }
            _ => {
                let mode = if a.class == AnimClass::Exit { "out" } else { "in" };
                let _ = write!(out, "<anim:transitionFilter{attrs} smil:type=\"fade\" smil:subtype=\"crossfade\" smil:mode=\"{mode}\"/>");
            }
        }
        out.push_str("</anim:par>");
    }
    out.push_str("</anim:par></anim:seq></anim:par>");
}

pub(crate) fn read_animations(page: &XmlElem, ids: &HashMap<&str, ShapeId>) -> Vec<Animation> {
    let Some(sequence) = page.child("anim:par").and_then(|root| root.child("anim:seq")) else { return Vec::new() };
    sequence.elems().flat_map(|group| group.elems().map(move |el| (group, el))).filter_map(|(group, el)| {
        let node = el.elems().find(|child| child.attr("smil:targetElement").is_some())?;
        let shape = *ids.get(node.attr("smil:targetElement")?)?;
        let start = match el.attr("presentation:node-type") {
            Some("with-previous") => AnimStart::WithPrevious,
            Some("after-previous") => AnimStart::AfterPrevious,
            _ => AnimStart::OnClick,
        };
        let class = match el.attr("presentation:preset-class") {
            Some("exit") => AnimClass::Exit,
            Some("emphasis") => AnimClass::Emphasis,
            Some("motion-path") => AnimClass::Path,
            Some("media-call") => AnimClass::Media,
            _ => AnimClass::Entrance,
        };
        let text_build = match el.attr("lantern:text-build") {
            Some("paragraph") => TextBuild::ByParagraph,
            Some("word") => TextBuild::ByWord,
            Some("letter") => TextBuild::ByLetter,
            _ => TextBuild::AsOne,
        };
        let trigger = group.attr("smil:begin").and_then(|s| ids.get(s.strip_suffix(".click")?).copied());
        Some(Animation {
            shape, class, start, trigger, text_build,
            effect: el.attr("lantern:effect").unwrap_or(if class == AnimClass::Exit { "fadeOut" } else { "fade" }).into(),
            option: el.attr("lantern:option").unwrap_or_default().into(),
            duration_ms: node.attr("smil:dur").and_then(parse_clock).unwrap_or(500),
            delay_ms: node.attr("smil:begin").and_then(parse_clock).unwrap_or(0),
            repeat: el.attr("lantern:repeat").and_then(|s| s.parse().ok()).unwrap_or(1),
            rewind: node.attr("smil:fill") == Some("remove"),
            auto_reverse: node.attr("smil:autoReverse") == Some("true"),
            paragraph: el.attr("lantern:paragraph").and_then(|s| s.parse().ok()),
            amount: el.attr("lantern:amount").and_then(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite()),
            path: node.attr("lantern:path").or_else(|| node.attr("svg:path")).map(str::to_owned),
            ..Default::default()
        })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_click_group_keeps_its_follow_up_and_main_starts_automatically() -> Result<(), crate::OdpError> {
        let shape = ShapeId(1);
        let trigger = ShapeId(2);
        let animations = [
            Animation { shape, trigger: Some(trigger), ..Default::default() },
            Animation { shape, trigger: Some(trigger), start: AnimStart::AfterPrevious, ..Default::default() },
            Animation { shape, start: AnimStart::WithPrevious, ..Default::default() },
        ];
        let mut xml = String::from("<draw:page>");
        write_animations(SlideId(3), &animations, &HashSet::from([shape, trigger]), &mut xml);
        xml.push_str("</draw:page>");
        let page = crate::xml::parse_xml(xml.as_bytes())?;
        let sequence = page.child("anim:par").and_then(|root| root.child("anim:seq"))
            .ok_or_else(|| crate::OdpError::Invalid("missing timing sequence".into()))?;
        let groups: Vec<_> = sequence.elems().collect();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].attr("smil:begin"), Some("Shape2.click"));
        assert_eq!(groups[0].elems().nth(1).and_then(|el| el.attr("smil:begin")), Some("Effect3_0.end"));
        assert_eq!(groups[1].attr("smil:begin"), Some("0ms"));
        let reopened = read_animations(&page, &HashMap::from([("Shape1", shape), ("Shape2", trigger)]));
        assert_eq!(
            reopened.iter().map(|a| (a.trigger, a.start)).collect::<Vec<_>>(),
            [(Some(trigger), AnimStart::OnClick), (Some(trigger), AnimStart::AfterPrevious), (None, AnimStart::WithPrevious)]
        );
        Ok(())
    }
}
