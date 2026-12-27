// SPDX-License-Identifier: LicenseRef-Apache-2.0-with-Commons-Clause
// Copyright 2026 Manuel Finessi. See LICENSE.
//! Fields of texts (`%<\AcVar Date \f "dd/MM/yyyy">%`, `%<\AcObjProp Object(%<\_ObjId 12>%).Area>%`...):
//! what they give, as AutoCAD gives it. A field is kept with its text (`Text::field`,
//! `MText::field`): the text with its field codes; objects are named by their id. A
//! text with a field that cannot be worked out keeps the value it has.

use crate::document::Document;
use crate::entity::{EntityId, EntityKind};
use std::path::{Path, PathBuf};

/// A local date and time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    /// 0 = Sunday.
    pub weekday: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

impl Moment {
    /// Now, local time (UTC where the time zone cannot be known).
    pub fn now() -> Moment {
        #[cfg(windows)]
        {
            let mut st = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::SYSTEMTIME>() };
            unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut st) };
            Moment::from_system(&st)
        }
        #[cfg(not(windows))]
        {
            Moment::of(std::time::SystemTime::now())
        }
    }

    /// A time of the system (as file times are), local time.
    pub fn of(t: std::time::SystemTime) -> Moment {
        let secs = match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        };
        let utc = Moment::utc(secs);
        #[cfg(windows)]
        {
            let st = utc.to_system();
            let mut local = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::SYSTEMTIME>() };
            if unsafe { windows_sys::Win32::System::Time::SystemTimeToTzSpecificLocalTime(std::ptr::null(), &st, &mut local) } != 0 {
                return Moment::from_system(&local);
            }
        }
        utc
    }

    /// A date of AutoCAD (TDCREATE...): a Julian day and its fraction from midnight.
    pub fn from_julian(j: f64) -> Moment {
        let days = j.floor() as i64 - 2_440_588;
        let secs = ((j - j.floor()) * 86_400.0).round() as i64;
        Moment::utc(days * 86_400 + secs)
    }

    /// The same, of this moment.
    pub fn julian(self) -> f64 {
        // Howard Hinnant's days from civil.
        let (y, m, d) = (self.year as i64 - i64::from(self.month <= 2), self.month as i64, self.day as i64);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        (days + 2_440_588) as f64 + (self.hour as f64 * 3600.0 + self.minute as f64 * 60.0 + self.second as f64) / 86_400.0
    }

    /// A date of AutoCAD in UTC (TDUCREATE...) in local time.
    pub fn local_julian(utc: f64) -> f64 {
        let secs = ((utc - 2_440_588.0) * 86_400.0).round() as i64;
        let t = if secs >= 0 { std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs as u64) } else { std::time::UNIX_EPOCH - std::time::Duration::from_secs(secs.unsigned_abs()) };
        Moment::of(t).julian()
    }

    /// A date of AutoCAD in local time in UTC.
    pub fn utc_julian(local: f64) -> f64 {
        // The difference from UTC at that time.
        local - (Moment::local_julian(local) - local)
    }

    /// The UTC time of seconds since 1970 (Howard Hinnant's civil date).
    fn utc(secs: i64) -> Moment {
        let days = secs.div_euclid(86_400);
        let rem = secs.rem_euclid(86_400);
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        Moment {
            year: year as u16,
            month: month as u16,
            day: day as u16,
            weekday: (days + 4).rem_euclid(7) as u16,
            hour: (rem / 3600) as u16,
            minute: (rem % 3600 / 60) as u16,
            second: (rem % 60) as u16,
        }
    }

    #[cfg(windows)]
    fn from_system(st: &windows_sys::Win32::Foundation::SYSTEMTIME) -> Moment {
        Moment { year: st.wYear, month: st.wMonth, day: st.wDay, weekday: st.wDayOfWeek, hour: st.wHour, minute: st.wMinute, second: st.wSecond }
    }

    #[cfg(windows)]
    fn to_system(self) -> windows_sys::Win32::Foundation::SYSTEMTIME {
        windows_sys::Win32::Foundation::SYSTEMTIME {
            wYear: self.year,
            wMonth: self.month,
            wDayOfWeek: self.weekday,
            wDay: self.day,
            wHour: self.hour,
            wMinute: self.minute,
            wSecond: self.second,
            wMilliseconds: 0,
        }
    }
}

/// What the fields are worked out with.
#[derive(Clone, Debug)]
pub struct FieldContext {
    pub now: Moment,
    /// The file of the drawing (`None`: never saved).
    pub file: Option<PathBuf>,
    /// When the drawing was last saved.
    pub saved: Option<Moment>,
    /// When its file was created (what AutoCAD shows as the creation date).
    pub created: Option<Moment>,
    pub login: String,
    /// The layout being shown ("Model").
    pub layout: String,
    /// Names of days and months in the language of the system (Windows), otherwise
    /// in English: set to false for the same results everywhere (tests).
    pub system_locale: bool,
}

impl FieldContext {
    /// Now, for a drawing in a file (its time is that of the last save).
    pub fn new(file: Option<&Path>) -> FieldContext {
        let meta = file.and_then(|f| std::fs::metadata(f).ok());
        let saved = meta.as_ref().and_then(|m| m.modified().ok()).map(Moment::of);
        let created = meta.as_ref().and_then(|m| m.created().ok()).map(Moment::of);
        FieldContext {
            now: Moment::now(),
            file: file.map(Path::to_path_buf),
            saved,
            created,
            login: std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default(),
            layout: "Model".into(),
            system_locale: true,
        }
    }
}

/// What a text with fields gives: `None` when a field of it cannot be worked out.
/// `escape`: the values go into a multiline text (its backslashes and braces escaped).
pub fn evaluate(doc: &Document, text: &str, ctx: &FieldContext, escape: bool) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("%<") {
        out.push_str(&rest[..i]);
        let len = field_len(&rest[i..])?;
        let value = field(doc, &rest[i + 2..i + len - 2], ctx)?;
        if escape {
            for c in value.chars() {
                if matches!(c, '\\' | '{' | '}') {
                    out.push('\\');
                }
                out.push(c);
            }
        } else {
            out.push_str(&value);
        }
        rest = &rest[i + len..];
    }
    out.push_str(rest);
    Some(out)
}

/// A field code as AutoCAD keeps it: the fields inside it become `%<\_FldIdx i>%`
/// and the objects `%<\_ObjIdx i>%`; returns the code, the fields inside (without
/// their `%<` `>%`) and the objects.
pub fn split(code: &str) -> (String, Vec<String>, Vec<EntityId>) {
    let (mut out, mut fields, mut objects) = (String::new(), vec![], vec![]);
    let mut rest = code;
    while let Some(i) = rest.find("%<") {
        out.push_str(&rest[..i]);
        let Some(len) = field_len(&rest[i..]) else { break };
        let inner = &rest[i + 2..i + len - 2];
        match inner.strip_prefix("\\_ObjId").and_then(|n| n.trim().parse::<u64>().ok()) {
            Some(id) => {
                out.push_str(&format!("%<\\_ObjIdx {}>%", objects.len()));
                objects.push(EntityId(id));
            }
            None => {
                out.push_str(&format!("%<\\_FldIdx {}>%", fields.len()));
                fields.push(inner.to_string());
            }
        }
        rest = &rest[i + len..];
    }
    out.push_str(rest);
    (out, fields, objects)
}

/// The objects a text with fields names.
pub fn objects(code: &str) -> Vec<EntityId> {
    let (_, fields, mut objects) = split(code);
    for f in fields {
        objects.extend(self::objects(&f));
    }
    objects
}

/// The evaluator of a field code: `AcVar` for `\AcVar Date`, `AcObjProp` for
/// `\AcObjProp.16.2 Object(...)`.
pub fn evaluator(code: &str) -> String {
    code.trim_start().trim_start_matches('\\').split([' ', '.', '\\']).next().unwrap_or("").to_string()
}

/// Length of the field that starts the text (`%<` ... `>%`, fields inside included).
fn field_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let (mut depth, mut i) = (0, 0);
    while i + 1 < b.len() {
        if b[i] == b'%' && b[i + 1] == b'<' {
            depth += 1;
            i += 2;
        } else if b[i] == b'>' && b[i + 1] == b'%' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return Some(i);
            }
        } else {
            i += 1;
        }
    }
    None
}

/// The format of a field (`\f "..."`), and what comes before it.
fn split_format(code: &str) -> (&str, &str) {
    // The format of the field, not of the fields inside it.
    let mut depth = 0;
    let mut at = None;
    for (i, _) in code.char_indices() {
        let rest = &code[i..];
        if rest.starts_with("%<") {
            depth += 1;
        } else if rest.starts_with(">%") && depth > 0 {
            depth -= 1;
        } else if depth == 0 && rest.starts_with("\\f \"") {
            at = Some(i);
        }
    }
    match at {
        Some(i) => {
            let f = &code[i + 4..];
            (code[..i].trim(), f.strip_suffix('"').unwrap_or(f).trim_end_matches('"'))
        }
        None => (code.trim(), ""),
    }
}

/// What one field gives.
fn field(doc: &Document, code: &str, ctx: &FieldContext) -> Option<String> {
    let (head, format) = split_format(code);
    if let Some(name) = head.strip_prefix("\\AcVar") {
        let name = name.trim();
        return match name.to_ascii_lowercase().as_str() {
            "date" => Some(date(ctx.now, format, ctx.system_locale)),
            "savedate" => ctx.saved.map(|m| date(m, format, ctx.system_locale)),
            "filename" => ctx.file.as_deref().map(|p| file_name(p, format)),
            "login" => Some(case(&ctx.login, digit_after(format, "%tc"))),
            "ctab" => Some(case(&ctx.layout, digit_after(format, "%tc"))),
            // The creation of the file, as AutoCAD shows it (not TDCREATE).
            "createdate" => ctx.created.map(|m| date(m, format, ctx.system_locale)),
            n => {
                let p = &doc.header.properties;
                let v = match n {
                    "title" => &p.title,
                    "subject" => &p.subject,
                    "author" => &p.author,
                    "keywords" => &p.keywords,
                    "comments" => &p.comments,
                    "lastsavedby" => &p.last_saved_by,
                    "hyperlinkbase" => &p.hyperlink_base,
                    _ => {
                        let key = n.strip_prefix("customdp.")?;
                        &p.custom.iter().find(|(k, _)| k.eq_ignore_ascii_case(key))?.1
                    }
                };
                // An empty property shows dashes, as with AutoCAD.
                Some(if v.is_empty() { "----".to_string() } else { case(v, digit_after(format, "%tc")) })
            }
        };
    }
    // A formula: the fields inside it worked out, then the arithmetic.
    if let Some(expr) = head.strip_prefix("\\AcExpr") {
        let expr = evaluate(doc, expr.trim(), ctx, false)?;
        let v = Formula { s: expr.as_bytes(), i: 0 }.value()?;
        return v.is_finite().then(|| number(doc, v, format));
    }
    if let Some(rest) = head.strip_prefix("\\AcObjProp") {
        // \AcObjProp[.16.2] Object(%<\_ObjId 12>%).Area
        let start = rest.find("Object(")? + 7;
        let inner = &rest[start..];
        let id_code = inner.strip_prefix("%<\\_ObjId")?;
        let close = id_code.find(">%")?;
        let id = EntityId(id_code[..close].trim().parse().ok()?);
        let prop = id_code[close + 2..].strip_prefix(").")?.trim();
        return object_property(doc, id, prop, format);
    }
    None
}

/// The arithmetic of a formula field: numbers, + - * / and parentheses (AutoCAD gives
/// none for ^).
struct Formula<'a> {
    s: &'a [u8],
    i: usize,
}

impl Formula<'_> {
    fn value(mut self) -> Option<f64> {
        let v = self.sum()?;
        self.space();
        (self.i == self.s.len()).then_some(v)
    }

    fn space(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn next_is(&mut self, c: u8) -> bool {
        self.space();
        let yes = self.s.get(self.i) == Some(&c);
        if yes {
            self.i += 1;
        }
        yes
    }

    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            if self.next_is(b'+') {
                v += self.product()?;
            } else if self.next_is(b'-') {
                v -= self.product()?;
            } else {
                return Some(v);
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            if self.next_is(b'*') {
                v *= self.unary()?;
            } else if self.next_is(b'/') {
                v /= self.unary()?;
            } else {
                return Some(v);
            }
        }
    }

    fn unary(&mut self) -> Option<f64> {
        if self.next_is(b'-') {
            return Some(-self.unary()?);
        }
        if self.next_is(b'+') {
            return self.unary();
        }
        if self.next_is(b'(') {
            let v = self.sum()?;
            return self.next_is(b')').then_some(v);
        }
        self.space();
        let start = self.i;
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == b'.' || *c == b'e' || *c == b'E') {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()
    }
}

/// A property of an object.
fn object_property(doc: &Document, id: EntityId, prop: &str, format: &str) -> Option<String> {
    let e = doc.entity(id)?;
    let k = &e.kind;
    let len = |v: f64| number(doc, v, format);
    match prop.to_ascii_lowercase().as_str() {
        "area" => crate::geometry::object_area(k).map(|a| number(doc, a.0, format)),
        "length" => match k {
            EntityKind::Line(l) => Some(len(l.start.distance(l.end))),
            EntityKind::Polyline(_) | EntityKind::Spline(_) => crate::geometry::object_area(k).map(|a| len(a.1)),
            _ => None,
        },
        "radius" => match k {
            EntityKind::Circle(c) => Some(len(c.radius)),
            EntityKind::Arc(a) => Some(len(a.radius)),
            _ => None,
        },
        "diameter" => match k {
            EntityKind::Circle(c) => Some(len(2.0 * c.radius)),
            _ => None,
        },
        "circumference" => match k {
            EntityKind::Circle(c) => Some(len(std::f64::consts::TAU * c.radius)),
            _ => None,
        },
        "arclength" => match k {
            EntityKind::Arc(a) => Some(len(a.radius * draftwork_geom::normalize_angle(a.end_angle - a.start_angle))),
            _ => None,
        },
        "layer" => Some(case(&e.layer, digit_after(format, "%tc"))),
        _ => None,
    }
}

/// A number with the format of a field: units (%lu, decimal only), precision (%pr),
/// prefix and suffix (%ps[a,b]), factor (%ct8[f]), decimal separator (%ds), zeros
/// (%zs 8: trailing ones dropped). Without a format, six decimals (AutoCAD).
fn number(doc: &Document, v: f64, format: &str) -> String {
    if format.is_empty() {
        return format!("{v:.6}");
    }
    let opt = |key: &str| -> Option<&str> {
        let i = format.find(key)? + key.len();
        let rest = &format[i..];
        let end = rest.find('%').unwrap_or(rest.len());
        Some(&rest[..end])
    };
    let int = |key: &str| opt(key).and_then(|s| s.trim().parse::<i64>().ok());
    let bracket = |key: &str| opt(key).and_then(|s| s.strip_prefix('[')).and_then(|s| s.strip_suffix(']'));
    let precision = int("%pr").unwrap_or(doc.header.luprec as i64).clamp(0, 8) as usize;
    let factor = bracket("%ct8").and_then(|s| s.parse::<f64>().ok()).unwrap_or(1.0);
    let mut text = format!("{:.*}", precision, v * factor);
    if int("%zs").is_some_and(|z| z & 8 != 0) && text.contains('.') {
        text = text.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if let Some(c) = int("%ds").and_then(|c| char::from_u32(c as u32)) {
        text = text.replace('.', &c.to_string());
    }
    let (prefix, suffix) = bracket("%ps").and_then(|s| s.split_once(',')).unwrap_or(("", ""));
    format!("{prefix}{text}{suffix}")
}

/// The name of the file of the drawing with a format: %fn0 to %fn7 (as AutoCAD gives
/// them, %fn5 the folder with the extension) and the case (%tc1 upper, %tc2 lower, %tc3
/// first letter, %tc4 each word).
fn file_name(p: &Path, format: &str) -> String {
    // The separators of the system (a path may come with '/' on Windows).
    let own: String = p.display().to_string().chars().map(|c| if c == '/' || c == '\\' { std::path::MAIN_SEPARATOR } else { c }).collect();
    let p = Path::new(&own);
    let full = p.display().to_string();
    let folder = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let code = |key: &str| digit_after(format, key);
    let sep = std::path::MAIN_SEPARATOR;
    let text = match code("%fn") {
        Some(1) => folder,
        Some(2) => stem,
        Some(3) => format!("{folder}{sep}{stem}"),
        Some(4) => ext,
        Some(5) => format!("{folder}.{ext}"),
        Some(6) => name,
        _ => full,
    };
    case(&text, code("%tc"))
}

/// The digit after a code of a format (`%tc1`: 1).
fn digit_after(format: &str, key: &str) -> Option<u32> {
    format.find(key).and_then(|i| format[i + key.len()..].chars().next()).and_then(|c| c.to_digit(10))
}

/// The properties of an object a field can show.
pub fn object_properties(doc: &Document, id: EntityId) -> Vec<&'static str> {
    ["Area", "Length", "Radius", "Diameter", "Circumference", "ArcLength", "Layer"].into_iter().filter(|p| object_property(doc, id, p, "").is_some()).collect()
}

/// The code of a field of the drawing (`Date`, `SaveDate`, `Filename`, `Login`,
/// `ctab`) with a format, as AutoCAD writes it.
pub fn variable_code(name: &str, format: &str) -> String {
    if format.is_empty() { format!("%<\\AcVar {name}>%") } else { format!("%<\\AcVar {name} \\f \"{format}\">%") }
}

/// The code of a field of a property of an object with a format.
pub fn object_code(id: EntityId, prop: &str, format: &str) -> String {
    let object = format!("%<\\AcObjProp Object(%<\\_ObjId {}>%).{prop}", id.0);
    if format.is_empty() { format!("{object}>%") } else { format!("{object} \\f \"{format}\">%") }
}

/// Text in a case: 1 upper, 2 lower, 3 first letter, 4 each word.
fn case(s: &str, tc: Option<u32>) -> String {
    let first = |w: &str| {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect::<String>()).unwrap_or_default()
    };
    match tc {
        Some(1) => s.to_uppercase(),
        Some(2) => s.to_lowercase(),
        Some(3) => first(s),
        Some(4) => s.split(' ').map(first).collect::<Vec<_>>().join(" "),
        _ => s.to_string(),
    }
}

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// A date with a format of AutoCAD: the pictures of Windows (`dd/MM/yyyy`, `dddd`,
/// `MMMM`, `HH:mm:ss`, `h:mm tt`, text between quotes) or `%x`, `%#x` (short and long
/// date), `%X` (time), `%c`, `%#c` (date and time); none: the short date.
pub fn date(m: Moment, format: &str, system: bool) -> String {
    let (date_style, time) = match format {
        "" | "%x" => (Some(false), false),
        "%#x" => (Some(true), false),
        "%X" => (None, true),
        "%c" => (Some(false), true),
        "%#c" => (Some(true), true),
        _ => return picture(m, format, system),
    };
    let mut parts = vec![];
    if let Some(long) = date_style {
        parts.push(system_date(m, if long { 2 } else { 1 }, None).filter(|_| system).unwrap_or_else(|| {
            if long { picture(m, "dddd, MMMM d, yyyy", false) } else { picture(m, "M/d/yyyy", false) }
        }));
    }
    if time {
        parts.push(system_time(m, None).filter(|_| system).unwrap_or_else(|| picture(m, "h:mm:ss tt", false)));
    }
    parts.join(" ")
}

/// A date with a picture, each part written on its own.
fn picture(m: Moment, format: &str, system: bool) -> String {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            // Text between quotes.
            let mut j = i + 1;
            while j < chars.len() && chars[j] != '\'' {
                out.push(chars[j]);
                j += 1;
            }
            i = j + 1;
            continue;
        }
        let mut n = 1;
        while i + n < chars.len() && chars[i + n] == c {
            n += 1;
        }
        let token: String = chars[i..i + n].iter().collect();
        let in_date = matches!(c, 'd' | 'M' | 'y' | 'g');
        let in_time = matches!(c, 'h' | 'H' | 'm' | 's' | 't');
        let text = if in_date && system {
            system_date(m, 0, Some(&token))
        } else if in_time && system {
            system_time(m, Some(&token))
        } else {
            None
        };
        let text = text.unwrap_or_else(|| english(m, c, n).unwrap_or(token));
        // No AM/PM in the language: the space before it goes too (Windows).
        if c == 't' && text.is_empty() {
            out.truncate(out.trim_end().len());
        }
        out.push_str(&text);
        i += n;
    }
    out
}

/// A part of a date in English.
fn english(m: Moment, c: char, n: usize) -> Option<String> {
    let h12 = if m.hour % 12 == 0 { 12 } else { m.hour % 12 };
    let two = |v: u16| format!("{v:02}");
    Some(match (c, n) {
        ('d', 1) => m.day.to_string(),
        ('d', 2) => two(m.day),
        ('d', 3) => DAYS[m.weekday as usize % 7][..3].to_string(),
        ('d', _) => DAYS[m.weekday as usize % 7].to_string(),
        ('M', 1) => m.month.to_string(),
        ('M', 2) => two(m.month),
        ('M', 3) => MONTHS[(m.month as usize + 11) % 12][..3].to_string(),
        ('M', _) => MONTHS[(m.month as usize + 11) % 12].to_string(),
        ('y', 1) => (m.year % 100).to_string(),
        ('y', 2) => two(m.year % 100),
        ('y', _) => m.year.to_string(),
        ('h', 1) => h12.to_string(),
        ('h', _) => two(h12),
        ('H', 1) => m.hour.to_string(),
        ('H', _) => two(m.hour),
        ('m', 1) => m.minute.to_string(),
        ('m', _) => two(m.minute),
        ('s', 1) => m.second.to_string(),
        ('s', _) => two(m.second),
        ('t', 1) => (if m.hour < 12 { "A" } else { "P" }).to_string(),
        ('t', _) => (if m.hour < 12 { "AM" } else { "PM" }).to_string(),
        _ => return None,
    })
}

/// A date written by Windows in the language of the user: a picture, or the short (1)
/// or long (2) date.
#[cfg(windows)]
fn system_date(m: Moment, flags: u32, picture: Option<&str>) -> Option<String> {
    let st = m.to_system();
    let pic: Option<Vec<u16>> = picture.map(|p| p.encode_utf16().chain([0]).collect());
    let pic_ptr = pic.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
    let mut buf = [0u16; 256];
    let n = unsafe { windows_sys::Win32::Globalization::GetDateFormatEx(std::ptr::null(), flags, &st, pic_ptr, buf.as_mut_ptr(), buf.len() as i32, std::ptr::null()) };
    (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
}

#[cfg(windows)]
fn system_time(m: Moment, picture: Option<&str>) -> Option<String> {
    let st = m.to_system();
    let pic: Option<Vec<u16>> = picture.map(|p| p.encode_utf16().chain([0]).collect());
    let pic_ptr = pic.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
    let mut buf = [0u16; 256];
    let n = unsafe { windows_sys::Win32::Globalization::GetTimeFormatEx(std::ptr::null(), 0, &st, pic_ptr, buf.as_mut_ptr(), buf.len() as i32) };
    (n > 0).then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
}

#[cfg(not(windows))]
fn system_date(_: Moment, _: u32, _: Option<&str>) -> Option<String> {
    None
}

#[cfg(not(windows))]
fn system_time(_: Moment, _: Option<&str>) -> Option<String> {
    None
}

impl Document {
    /// Works out again the fields of the texts (model, layouts and blocks), as AutoCAD
    /// does when a drawing is opened, saved or regenerated; returns how many texts
    /// changed. Not undoable: what the fields give is not an edit.
    pub fn update_fields(&mut self, ctx: &FieldContext) -> usize {
        // The object with its texts as their fields give them, when they change.
        let value = |doc: &Document, k: &EntityKind| -> Option<EntityKind> {
            let eval = |field: &Option<String>, old: &str, escape: bool| field.as_deref().and_then(|f| evaluate(doc, f, ctx, escape)).filter(|v| v != old);
            match k {
                EntityKind::Text(t) => eval(&t.field, &t.value, false).map(|v| EntityKind::Text(crate::entity::Text { value: v, ..t.clone() })),
                EntityKind::MText(m) => eval(&m.field, &m.value, true).map(|v| EntityKind::MText(crate::entity::MText { value: v, ..m.clone() })),
                EntityKind::AttDef(a) => eval(&a.text.field, &a.default, false).map(|v| EntityKind::AttDef(crate::entity::AttDef { default: v, ..a.clone() })),
                EntityKind::Insert(i) => {
                    let mut n = i.clone();
                    let mut changed = false;
                    for a in &mut n.attributes {
                        if let Some(v) = eval(&a.text.field, &a.text.value, false) {
                            a.text.value = v;
                            changed = true;
                        }
                    }
                    changed.then_some(EntityKind::Insert(n))
                }
                _ => None,
            }
        };
        let set = |k: &mut EntityKind, v: EntityKind| *k = v;
        let mut count = 0;
        let changed: Vec<(EntityId, EntityKind)> = self.entities().filter_map(|e| value(self, &e.kind).map(|v| (e.id, v))).collect();
        for (id, v) in changed {
            let Some(mut e) = self.entity(id).cloned() else { continue };
            set(&mut e.kind, v);
            let tx = self.tx.take();
            self.replace_with(id, e, true);
            self.tx = tx;
            count += 1;
        }
        // Texts of the blocks (and of the layouts not shown).
        let mut in_blocks: Vec<(String, usize, EntityKind)> = vec![];
        for (name, b) in self.blocks.iter() {
            for (i, e) in b.entities.iter().enumerate() {
                if let Some(v) = value(self, &e.kind) {
                    in_blocks.push((name.clone(), i, v));
                }
            }
        }
        if !in_blocks.is_empty() {
            for (name, i, v) in in_blocks {
                if let Some(e) = self.blocks.get_mut(&name).and_then(|b| std::sync::Arc::make_mut(b).entities.get_mut(i)) {
                    set(&mut e.kind, v);
                    e.touched = true;
                    count += 1;
                }
            }
            self.recompute_bboxes();
            self.touch();
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::{Circle, Entity, Line, MText, Text};
    use draftwork_geom::Point2;

    fn ctx() -> FieldContext {
        let now = Moment { year: 2026, month: 12, day: 25, weekday: 5, hour: 22, minute: 4, second: 19 };
        FieldContext {
            now,
            file: Some(PathBuf::from(r"C:\work\fld\g.dxf")),
            saved: Some(now),
            created: None,
            login: "king".into(),
            layout: "Model".into(),
            system_locale: false,
        }
    }

    /// The drawing properties and the creation date, as AutoCAD shows them.
    #[test]
    fn properties_and_creation() {
        let mut doc = Document::new();
        let p = &mut doc.header.properties;
        (p.title, p.author) = ("My title".into(), "Ann Author".into());
        p.custom.push(("Prog".into(), "XYZ".into()));
        let created = Moment { year: 2026, month: 12, day: 27, weekday: 0, hour: 20, minute: 46, second: 10 };
        let ev = |s: &str| evaluate(&doc, s, &FieldContext { created: Some(created), ..ctx() }, false);
        assert_eq!(ev(r#"%<\AcVar Title>%|%<\AcVar Author \f "%tc1">%|%<\AcVar Subject>%"#).unwrap(), "My title|ANN AUTHOR|----");
        assert_eq!(ev(r"%<\AcVar CustomDP.prog>%").unwrap(), "XYZ");
        assert_eq!(ev(r"%<\AcVar CustomDP.Other>%"), None);
        assert_eq!(ev(r#"%<\AcVar CreateDate \f "dd/MM/yyyy HH:mm">%"#).unwrap(), "27/12/2026 20:46");
        // Julian dates both ways.
        let m = Moment::from_julian(2_461_402.865_393_519);
        assert_eq!((m.year, m.month, m.day, m.weekday, m.hour, m.minute, m.second), (2026, 12, 27, 0, 20, 46, 10));
        assert!((m.julian() - 2_461_402.865_393_519).abs() < 1.0 / 86_400.0);
        let j = 2_461_402.5;
        assert!((Moment::utc_julian(Moment::local_julian(j)) - j).abs() < 1e-9);
    }

    /// Dates, file names, objects, as AutoCAD writes them.
    #[test]
    fn fields_as_autocad() {
        let mut doc = Document::new();
        let c = doc.add(Entity::new(Circle { center: Point2::new(100.0, 0.0), radius: 10.0 }));
        let l = doc.add(Entity::new(Line::new(Point2::new(100.0, 50.0), Point2::new(130.0, 90.0))));
        let ev = |doc: &Document, s: &str| evaluate(doc, s, &ctx(), false);
        assert_eq!(ev(&doc, r#"Date: %<\AcVar Date \f "dd/MM/yyyy">%"#).unwrap(), "Date: 25/12/2026");
        assert_eq!(ev(&doc, r#"%<\AcVar Date \f "yyyy-MM-dd HH:mm:ss">%"#).unwrap(), "2026-12-25 22:04:19");
        assert_eq!(ev(&doc, r#"%<\AcVar Date \f "dddd, MMMM d, yyyy 'at' h:mm tt">%"#).unwrap(), "Friday, December 25, 2026 at 10:04 PM");
        if std::path::MAIN_SEPARATOR == '\\' {
            let names: Vec<String> = (0..8).map(|i| ev(&doc, &format!(r#"%<\AcVar Filename \f "%fn{i}">%"#)).unwrap()).collect();
            assert_eq!(names, [r"C:\work\fld\g.dxf", r"C:\work\fld", "g", r"C:\work\fld\g", "dxf", r"C:\work\fld.dxf", "g.dxf", r"C:\work\fld\g.dxf"]);
            assert_eq!(ev(&doc, r#"%<\AcVar Filename \f "%tc1%fn0">%"#).unwrap(), r"C:\WORK\FLD\G.DXF");
        }
        assert_eq!(ev(&doc, r#"%<\AcVar Filename \f "%tc4%fn2">%"#).unwrap(), "G");
        assert_eq!(ev(&doc, r"%<\AcVar Login>%|%<\AcVar ctab>%").unwrap(), "king|Model");
        let area = format!(r#"A=%<\AcObjProp Object(%<\_ObjId {}>%).Area \f "%lu2%pr2">%"#, c.0);
        assert_eq!(ev(&doc, &area).unwrap(), "A=314.16");
        let m2 = format!(r#"%<\AcObjProp.16.2 Object(%<\_ObjId {}>%).Area \f "%lu2%pr2%ps[,m2]%ct8[0.01]%ds44">%"#, c.0);
        assert_eq!(ev(&doc, &m2).unwrap(), "3,14m2");
        let len = format!(r"L=%<\AcObjProp Object(%<\_ObjId {}>%).Length>%", l.0);
        assert_eq!(ev(&doc, &len).unwrap(), "L=50.000000");
        // What is not known keeps the text as it is.
        assert_eq!(ev(&doc, r"%<\AcVar Author>%").as_deref(), Some("----"));
        assert_eq!(ev(&doc, r"%<\AcVar CreateDate>%"), None);
        // Formulas, with the fields inside them.
        let a = format!(r#"%<\AcObjProp Object(%<\_ObjId {}>%).Area>%"#, c.0);
        assert_eq!(ev(&doc, &format!(r#"%<\AcExpr ({a}/4-0.5) \f "%lu2%pr1">%"#)).unwrap(), "78.0");
        assert_eq!(ev(&doc, r#"%<\AcExpr (3*(2+1)-10/4) \f "%lu2%pr2">%|%<\AcExpr (-2*-3) \f "%lu2%pr2">%"#).unwrap(), "6.50|6.00");
        assert_eq!(ev(&doc, r"%<\AcExpr (2^2)>%"), None);
        assert_eq!(ev(&doc, &format!(r"%<\AcObjProp Object(%<\_ObjId {}>%).Area>%", l.0 + 100)), None);
        // The codes the FIELD command writes.
        assert_eq!(variable_code("Date", "dd/MM/yyyy"), r#"%<\AcVar Date \f "dd/MM/yyyy">%"#);
        assert_eq!(variable_code("Login", ""), r"%<\AcVar Login>%");
        assert_eq!(ev(&doc, &variable_code("Login", "%tc1")).unwrap(), "KING");
        assert_eq!(object_code(c, "Area", "%lu2%pr2"), area[2..]);
        assert_eq!(object_code(l, "Length", ""), len[2..]);
        assert_eq!(object_properties(&doc, c), ["Area", "Radius", "Diameter", "Circumference", "Layer"]);
        assert_eq!(object_properties(&doc, l), ["Length", "Layer"]);
    }

    /// Field codes as AutoCAD keeps them in its FIELD objects.
    #[test]
    fn split_as_autocad() {
        let (code, fields, objects) = split(r#"A=%<\AcObjProp Object(%<\_ObjId 7>%).Area \f "%lu2">% %<\AcVar Date>%"#);
        assert_eq!(code, r"A=%<\_FldIdx 0>% %<\_FldIdx 1>%");
        assert_eq!(fields, [r#"\AcObjProp Object(%<\_ObjId 7>%).Area \f "%lu2""#, r"\AcVar Date"]);
        assert!(objects.is_empty());
        let (code, fields, objects) = split(&fields[0]);
        assert_eq!((code.as_str(), fields.len(), objects), (r#"\AcObjProp Object(%<\_ObjIdx 0>%).Area \f "%lu2""#, 0, vec![EntityId(7)]));
        assert_eq!(evaluator(r"\AcObjProp.16.2 Object(x)"), "AcObjProp");
        assert_eq!(evaluator(r"\AcVar Date"), "AcVar");
    }

    /// The texts follow their fields; multiline texts get their backslashes escaped.
    #[test]
    fn texts_follow_their_fields() {
        let mut doc = Document::new();
        let c = doc.add(Entity::new(Circle { center: Point2::ZERO, radius: 10.0 }));
        let mut t = Text::new(Point2::ZERO, 2.5, "R=1");
        t.field = Some(format!(r#"R=%<\AcObjProp Object(%<\_ObjId {}>%).Radius \f "%lu2%pr1">%"#, c.0));
        let t = doc.add(Entity::new(t));
        let mut m = MText::new(Point2::ZERO, 2.5, "old");
        m.field = Some(r#"%<\AcVar Filename \f "%fn1">%\P%<\AcVar Date \f "dd/MM/yyyy">%"#.into());
        let m = doc.add(Entity::new(m));
        assert_eq!(doc.update_fields(&ctx()), 2);
        let value = |doc: &Document, id| match &doc.entity(id).unwrap().kind {
            EntityKind::Text(t) => t.value.clone(),
            EntityKind::MText(m) => m.value.clone(),
            _ => unreachable!(),
        };
        assert_eq!(value(&doc, t), "R=10.0");
        if std::path::MAIN_SEPARATOR == '\\' {
            assert_eq!(value(&doc, m), r"C:\\work\\fld\P25/12/2026");
        }
        doc.modify(c, |e| {
            if let EntityKind::Circle(c) = &mut e.kind {
                c.radius = 12.5;
            }
        });
        assert_eq!(doc.update_fields(&ctx()), 1);
        assert_eq!(value(&doc, t), "R=12.5");
        assert_eq!(doc.update_fields(&ctx()), 0);
        // A text written anew loses its fields.
        doc.modify(t, |e| {
            if let EntityKind::Text(t) = &mut e.kind {
                t.value = "R=?".into();
            }
        });
        assert!(matches!(&doc.entity(t).unwrap().kind, EntityKind::Text(t) if t.field.is_none() && t.value == "R=?"));
    }
}
