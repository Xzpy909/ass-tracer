//! Variable fonts: one file with many weights, widths and other forms of a
//! font. It has one form in full, and lists of how numbers change on the way
//! to the others.

use super::reader::{i16_at, slice, u16_at, u32_at};
use crate::drawing::Point;

/// The most forms that are used of one font.
const MAX_FORMS: usize = 256;
/// Limit for broken or hostile fonts: the most points of a glyph with changes,
/// all lists of them together.
const MAX_POINTS: usize = 1 << 18;

/// How many points come after those of a glyph. They stand for its width and
/// height.
pub(super) const EXTRA_POINTS: usize = 4;

/// A form of a variable font.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Form {
    /// Where it is on each axis, from -1 to 1. At zero, the font is what it is
    /// without changes, also on an axis that is missing here.
    pub(super) place: Vec<f64>,
    pub(super) weight: Option<u16>,
    pub(super) is_italic: Option<bool>,
    /// The numbers of the names for the style and for PostScript.
    pub(super) style: Option<u16>,
    pub(super) postscript: Option<u16>,
}

/// What can change, like the weight.
struct Axis {
    tag: [u8; 4],
    min: f64,
    usual: f64,
    max: f64,
}

/// A number with 16 bits after the point.
fn fixed(data: &[u8], offset: usize) -> Option<f64> {
    Some(f64::from(u32_at(data, offset)?.cast_signed()) / 65536.0)
}

/// A number with 14 bits after the point.
fn fraction(data: &[u8], offset: usize) -> Option<f64> {
    Some(f64::from(i16_at(data, offset)?) / 16384.0)
}

/// The forms that have a name, or if there is none, those for all usual
/// weights. The first one is what the font is by itself.
pub(super) fn forms(fvar: &[u8], avar: &[u8]) -> Vec<Form> {
    read_forms(fvar, avar).unwrap_or_else(|| vec![Form::default()])
}

fn read_forms(fvar: &[u8], avar: &[u8]) -> Option<Vec<Form>> {
    let start = usize::from(u16_at(fvar, 4)?);
    let count = usize::from(u16_at(fvar, 8)?);
    let size = usize::from(u16_at(fvar, 10)?);
    let axes: Vec<Axis> = (0..count)
        .map(|i| {
            let axis = slice(fvar, start + i * size, 20)?;
            Some(Axis {
                tag: axis[..4].try_into().ok()?,
                min: fixed(axis, 4)?,
                usual: fixed(axis, 8)?,
                max: fixed(axis, 12)?,
            })
        })
        .collect::<Option<_>>()?;
    let curves = curves(avar, count);
    let form = |values: &[f64]| {
        let mut form = Form::default();
        for (i, (axis, value)) in axes.iter().zip(values).enumerate() {
            let value = value.max(axis.min).min(axis.max);
            let room = if value < axis.usual {
                axis.usual - axis.min
            } else {
                axis.max - axis.usual
            };
            let mut place = 0.0;
            if value != axis.usual && room > 0.0 {
                place = (value - axis.usual) / room;
            }
            if let Some(curve) = curves.get(i) {
                place = follow(curve, place);
            }
            form.place.push((place * 16384.0).round() / 16384.0);
            match &axis.tag {
                b"wght" => form.weight = Some(value.round() as u16),
                b"ital" => form.is_italic = Some(value > 0.5),
                // This is an angle against the hands of a clock.
                b"slnt" if form.is_italic != Some(true) => form.is_italic = Some(value < -1.0),
                _ => {}
            }
        }
        form
    };
    let usual: Vec<f64> = axes.iter().map(|axis| axis.usual).collect();
    let mut forms = vec![form(&usual)];
    let start = start + count * size;
    let size = usize::from(u16_at(fvar, 14)?);
    for i in 0..usize::from(u16_at(fvar, 12)?).min(MAX_FORMS) {
        let Some(record) = slice(fvar, start + i * size, size) else {
            break;
        };
        let values = (0..count).map(|i| fixed(record, 4 + 4 * i));
        let Some(values) = values.collect::<Option<Vec<f64>>>() else {
            break;
        };
        let named = Form {
            style: u16_at(record, 0),
            postscript: u16_at(record, 4 + 4 * count),
            ..form(&values)
        };
        match forms.iter_mut().find(|form| form.place == named.place) {
            Some(form) if form.style.is_none() => *form = named,
            Some(_) => {}
            None => forms.push(named),
        }
    }
    let weight = axes.iter().position(|axis| axis.tag == *b"wght");
    if forms.len() == 1
        && let Some(axis) = weight
    {
        for weight in (1..=9).map(|weight| f64::from(weight * 100)) {
            let mut values = usual.clone();
            values[axis] = weight;
            let is_there = (axes[axis].min..=axes[axis].max).contains(&weight);
            if is_there && weight != usual[axis] {
                forms.push(form(&values));
            }
        }
    }
    // If only the weight matters, the form that is not special in any other
    // way is the best one.
    let others = |form: &Form| -> f64 {
        let places = form.place.iter().enumerate();
        let others = places.filter(|(i, _)| Some(*i) != weight);
        others.map(|(_, place)| place.abs()).sum()
    };
    forms[1..].sort_by(|a, b| others(a).total_cmp(&others(b)));
    Some(forms)
}

/// How the places on each axis are shifted, as pairs of numbers.
fn curves(avar: &[u8], count: usize) -> Vec<Vec<(f64, f64)>> {
    let mut curves = Vec::new();
    let mut at = 8;
    while curves.len() < count
        && let Some(pairs) = u16_at(avar, at)
    {
        let pairs = (0..usize::from(pairs)).map_while(|i| {
            let at = at + 2 + 4 * i;
            fraction(avar, at).zip(fraction(avar, at + 2))
        });
        let pairs: Vec<(f64, f64)> = pairs.collect();
        at += 2 + 4 * pairs.len();
        curves.push(pairs);
    }
    curves
}

fn follow(curve: &[(f64, f64)], place: f64) -> f64 {
    let (Some(first), Some(last)) = (curve.first(), curve.last()) else {
        return place;
    };
    if place <= first.0 {
        return place - first.0 + first.1;
    }
    let next = curve.iter().position(|(from, _)| *from >= place);
    let Some(next) = next else {
        return place - last.0 + last.1;
    };
    let (a, b) = (curve[next - 1], curve[next]);
    a.1 + (place - a.0) * (b.1 - a.1) / (b.0 - a.0)
}

/// How much a change counts at a place, from 0 to 1. It has a start, a peak
/// and an end on each axis.
fn share(place: &[f64], region: impl Iterator<Item = Option<[f64; 3]>>) -> f64 {
    let mut share = 1.0;
    for (i, axis) in region.enumerate() {
        let Some([start, peak, end]) = axis else {
            return 0.0;
        };
        let at = place.get(i).copied().unwrap_or(0.0);
        if peak == 0.0 || at == peak || start > peak || peak > end || (start < 0.0 && end > 0.0) {
            continue;
        }
        if at <= start || at >= end {
            return 0.0;
        }
        share *= if at < peak {
            (at - start) / (peak - start)
        } else {
            (end - at) / (end - peak)
        };
    }
    share
}

/// How much the changes in each region of a table with lists of changes count.
pub(super) fn shares(table: &[u8], place: &[f64]) -> Option<Vec<f64>> {
    let regions = table.get(u32_at(table, 2)? as usize..)?;
    let axes = usize::from(u16_at(regions, 0)?);
    let shares = (0..usize::from(u16_at(regions, 2)?)).map(|region| {
        let axis = |axis: usize| {
            let start = 4 + 6 * (region * axes + axis);
            let number = |i: usize| fraction(regions, start + 2 * i);
            Some([number(0)?, number(1)?, number(2)?])
        };
        share(place, (0..axes).map(axis))
    });
    Some(shares.collect())
}

/// Lists of changes for single numbers.
#[derive(Clone, Copy)]
pub(super) struct Changes<'a> {
    table: &'a [u8],
    /// How much the changes in each region count.
    shares: &'a [f64],
}

impl<'a> Changes<'a> {
    pub(super) fn new(table: &'a [u8], shares: &'a [f64]) -> Self {
        Self { table, shares }
    }

    fn list(&self, list: u16) -> Option<&'a [u8]> {
        if list >= u16_at(self.table, 6)? {
            return None;
        }
        let start = u32_at(self.table, 8 + 4 * usize::from(list))?;
        self.table.get(start as usize..)
    }

    /// How much each of the changes counts that a list is about.
    pub(super) fn shares(&self, list: u16) -> Option<impl ExactSizeIterator<Item = f64>> {
        let list = self.list(list)?;
        let shares = self.shares;
        let regions = 0..usize::from(u16_at(list, 4)?);
        Some(regions.map(move |i| {
            let region = u16_at(list, 6 + 2 * i).map(usize::from);
            let share = region.and_then(|region| shares.get(region));
            share.copied().unwrap_or(0.0)
        }))
    }

    /// By how much a number changes, which is an entry in a list.
    pub(super) fn get(&self, list: u16, entry: u16) -> Option<f64> {
        let shares = self.shares(list)?;
        let list = self.list(list)?;
        if entry >= u16_at(list, 0)? {
            return None;
        }
        // The first numbers of each entry are longer than the others.
        let count = u16_at(list, 2)?;
        let is_long = count & 0x8000 != 0;
        let longer = usize::from(count & 0x7fff);
        let (long, short) = if is_long { (4, 2) } else { (2, 1) };
        let size = longer * long + shares.len().saturating_sub(longer) * short;
        let mut at = 6 + 2 * shares.len() + usize::from(entry) * size;
        let mut sum = 0.0;
        for (i, share) in shares.enumerate() {
            let size = if i < longer { long } else { short };
            let number = match size {
                4 => f64::from(u32_at(list, at)?.cast_signed()),
                2 => f64::from(i16_at(list, at)?),
                _ => f64::from(slice(list, at, 1)?[0].cast_signed()),
            };
            sum += share * number;
            at += size;
        }
        Some(sum)
    }

    /// By how much a number changes that has a table of its own for this.
    pub(super) fn of(&self, device: &[u8]) -> Option<f64> {
        if u16_at(device, 4)? != 0x8000 {
            return None;
        }
        self.get(u16_at(device, 0)?, u16_at(device, 2)?)
    }
}

/// By how much the width of a glyph changes, from the table `HVAR`.
pub(super) fn width_change(hvar: &[u8], glyph: u16, changes: Changes) -> Option<f64> {
    let map = match u32_at(hvar, 8)? {
        0 => return changes.get(0, glyph),
        offset => hvar.get(offset as usize..)?,
    };
    let (count, start) = if map.first()? & 1 == 0 {
        (usize::from(u16_at(map, 2)?), 4)
    } else {
        (u32_at(map, 2)? as usize, 6)
    };
    // The last entry is for all other glyphs.
    let entry = usize::from(glyph).min(count.checked_sub(1)?);
    let format = *map.get(1)?;
    let size = usize::from(format >> 4 & 3) + 1;
    let bytes = slice(map, start + entry * size, size)?;
    let number = bytes.iter().fold(0, |n: u32, b| n << 8 | u32::from(*b));
    let bits = u32::from(format & 15) + 1;
    changes.get((number >> bits) as u16, (number & ((1 << bits) - 1)) as u16)
}

/// By how much a measure of the whole font changes, from the table `MVAR`.
pub(super) fn measure_change(mvar: &[u8], tag: [u8; 4], place: &[f64]) -> Option<f64> {
    let table = mvar.get(usize::from(u16_at(mvar, 10)?)..)?;
    let shares = shares(table, place)?;
    let size = usize::from(u16_at(mvar, 6)?);
    let mut records = (0..usize::from(u16_at(mvar, 8)?)).map_while(|i| mvar.get(12 + i * size..));
    let record = records.find(|record| record.starts_with(&tag))?;
    Changes::new(table, &shares).get(u16_at(record, 4)?, u16_at(record, 6)?)
}

/// By how much the points of a glyph move, from the table `gvar`. The last
/// four are not a part of it. Points between two others go along with them, if
/// the ends of the contours are known.
pub(super) fn point_changes(
    gvar: &[u8],
    glyph: u16,
    place: &[f64],
    points: &[Point],
    ends: &[usize],
) -> Option<Vec<Point>> {
    let axes = usize::from(u16_at(gvar, 4)?);
    let peaks = gvar.get(u32_at(gvar, 8)? as usize..)?;
    if glyph >= u16_at(gvar, 12)? {
        return None;
    }
    let is_long = u16_at(gvar, 14)? & 1 != 0;
    let offset = |i: usize| {
        if is_long {
            u32_at(gvar, 20 + 4 * i).map(|offset| offset as usize)
        } else {
            u16_at(gvar, 20 + 2 * i).map(|offset| 2 * usize::from(offset))
        }
    };
    let all = gvar.get(u32_at(gvar, 16)? as usize..)?;
    let data = all.get(offset(glyph.into())?..offset(usize::from(glyph) + 1)?)?;
    let count = u16_at(data, 0)?;
    let mut body = usize::from(u16_at(data, 2)?);
    let mut shared = None;
    if count & 0x8000 != 0 {
        shared = point_numbers(data, &mut body)?;
    }
    let mut sum = vec![Point::default(); points.len()];
    let mut effort = 0;
    let mut header = 4;
    for _ in 0..count & 0x0fff {
        let size = usize::from(u16_at(data, header)?);
        let flags = u16_at(data, header + 2)?;
        header += 4;
        let mut tuple = || {
            let start = header;
            header += 2 * axes;
            data.get(start..header)
        };
        let peak = if flags & 0x8000 != 0 {
            tuple()?
        } else {
            peaks.get(usize::from(flags & 0x0fff) * 2 * axes..)?
        };
        let mut limits = None;
        if flags & 0x4000 != 0 {
            limits = Some((tuple()?, tuple()?));
        }
        let region = (0..axes).map(|i| {
            let peak = fraction(peak, 2 * i)?;
            Some(match limits {
                Some((start, end)) => [fraction(start, 2 * i)?, peak, fraction(end, 2 * i)?],
                None => [peak.min(0.0), peak, peak.max(0.0)],
            })
        });
        let share = share(place, region);
        let mut at = body;
        body += size;
        if share == 0.0 {
            continue;
        }
        let own;
        let numbers = if flags & 0x2000 != 0 {
            own = point_numbers(data, &mut at)?;
            &own
        } else {
            &shared
        };
        effort += points.len();
        if effort > MAX_POINTS {
            break;
        }
        let count = numbers.as_ref().map_or(points.len(), Vec::len);
        let xs = numbers_of(data, &mut at, count)?;
        let ys = numbers_of(data, &mut at, count)?;
        let changes = xs.into_iter().zip(ys).map(|(x, y)| Point { x, y });
        let Some(numbers) = numbers else {
            for (sum, change) in sum.iter_mut().zip(changes) {
                *sum = add(*sum, change, share);
            }
            continue;
        };
        let mut moves = vec![None; points.len()];
        for (i, change) in numbers.iter().zip(changes) {
            if let Some(point) = moves.get_mut(*i) {
                *point = Some(change);
            }
        }
        go_along(points, ends, &mut moves);
        for (sum, change) in sum.iter_mut().zip(moves) {
            *sum = add(*sum, change.unwrap_or_default(), share);
        }
    }
    Some(sum)
}

fn add(sum: Point, change: Point, share: f64) -> Point {
    Point {
        x: sum.x + change.x * share,
        y: sum.y + change.y * share,
    }
}

/// Lets points that do not say how they move follow their neighbours.
fn go_along(points: &[Point], ends: &[usize], moves: &mut [Option<Point>]) {
    let mut start = 0;
    for end in ends {
        let range = start..end + 1;
        start = end + 1;
        let (Some(points), Some(moves)) = (points.get(range.clone()), moves.get_mut(range)) else {
            return;
        };
        let known: Vec<usize> = (0..points.len()).filter(|i| moves[*i].is_some()).collect();
        for (k, &from) in known.iter().enumerate() {
            let to = known[(k + 1) % known.len()];
            let count = (to + points.len() - from - 1) % points.len();
            let (Some(a), Some(b)) = (moves[from], moves[to]) else {
                continue;
            };
            for i in (from + 1..=from + count).map(|i| i % points.len()) {
                let between = |get: fn(Point) -> f64| {
                    let (p, a, b) = (get(points[i]), (points[from], a), (points[to], b));
                    let (a, b) = ((get(a.0), get(a.1)), (get(b.0), get(b.1)));
                    let (a, b) = if a.0 <= b.0 { (a, b) } else { (b, a) };
                    if a.0 == b.0 {
                        if a.1 == b.1 { a.1 } else { 0.0 }
                    } else if p <= a.0 {
                        a.1
                    } else if p >= b.0 {
                        b.1
                    } else {
                        a.1 + (p - a.0) * (b.1 - a.1) / (b.0 - a.0)
                    }
                };
                moves[i] = Some(Point {
                    x: between(|p| p.x),
                    y: between(|p| p.y),
                });
            }
        }
    }
}

/// Reads a list of points. The inner `None` stands for all of them.
fn point_numbers(data: &[u8], at: &mut usize) -> Option<Option<Vec<usize>>> {
    let mut byte = || {
        *at += 1;
        data.get(*at - 1).copied().map(usize::from)
    };
    let mut count = byte()?;
    if count & 0x80 != 0 {
        count = (count & 0x7f) << 8 | byte()?;
    }
    if count == 0 {
        return Some(None);
    }
    let mut numbers = Vec::with_capacity(count);
    let mut last = 0;
    while numbers.len() < count {
        let run = byte()?;
        for _ in 0..(run & 0x7f) + 1 {
            last += if run & 0x80 != 0 {
                byte()? << 8 | byte()?
            } else {
                byte()?
            };
            numbers.push(last);
        }
    }
    numbers.truncate(count);
    Some(Some(numbers))
}

/// Reads numbers that are packed into runs of the same size.
fn numbers_of(data: &[u8], at: &mut usize, count: usize) -> Option<Vec<f64>> {
    let mut numbers = Vec::with_capacity(count);
    while numbers.len() < count {
        let run = slice(data, *at, 1)?[0];
        *at += 1;
        for _ in 0..(run & 0x3f) + 1 {
            numbers.push(match run >> 6 {
                0 => {
                    *at += 1;
                    f64::from(slice(data, *at - 1, 1)?[0].cast_signed())
                }
                1 => {
                    *at += 2;
                    f64::from(i16_at(data, *at - 2)?)
                }
                _ => 0.0,
            });
        }
    }
    numbers.truncate(count);
    Some(numbers)
}

/// The features that are different at a place: a list of pairs of the number
/// of a feature and what is there instead.
pub(super) fn other_features<'a>(table: &'a [u8], place: &[f64]) -> Option<Vec<(u16, &'a [u8])>> {
    if u16_at(table, 2)? == 0 {
        return None;
    }
    let part = |table: &'a [u8], at: usize| {
        let offset = u32_at(table, at).filter(|offset| *offset != 0)?;
        table.get(offset as usize..)
    };
    let variants = part(table, 10)?;
    let applies = |conditions: &'a [u8]| {
        (0..usize::from(u16_at(conditions, 0)?)).try_for_each(|i| {
            let condition = part(conditions, 2 + 4 * i)?;
            let axis = usize::from(u16_at(condition, 2)?);
            let at = place.get(axis).copied().unwrap_or(0.0);
            let range = fraction(condition, 4)?..=fraction(condition, 6)?;
            (u16_at(condition, 0)? == 1 && range.contains(&at)).then_some(())
        })
    };
    let count = u32_at(variants, 4)?.min(4096) as usize;
    let record = (0..count).map(|i| 8 + 8 * i).find(|record| {
        // Without conditions, it always applies.
        part(variants, *record).is_none_or(|conditions| applies(conditions).is_some())
    })?;
    let others = part(variants, record + 4)?;
    let features = (0..usize::from(u16_at(others, 4)?)).map_while(|i| {
        let record = 6 + 6 * i;
        Some((u16_at(others, record)?, part(others, record + 2)?))
    });
    Some(features.collect())
}
