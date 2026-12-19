//! Experimental ACC v25 reader. All offsets are checked and inferred from offline and online fixtures.
use crate::{
    incidents::{Incident, Race},
    server,
};
use std::io::Read;
type V = [f32; 2];
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}
struct Frame {
    p: V,
    y: f32,
    u: V,
    t: f64,
}
impl Frame {
    fn radius(&self, k: V) -> f32 {
        2.30 * dot(self.u, k).abs() + 1.01 * dot([-self.u[1], self.u[0]], k).abs()
    }
    // Separating axis test on approximate oriented body rectangles.
    fn gap(&self, b: &Frame) -> f32 {
        let d = [b.p[0] - self.p[0], b.p[1] - self.p[1]];
        if dot(d, d) > 30. || (b.y - self.y).abs() > 1.5 {
            return 99.;
        }
        let mut gap = -99f32;
        for [x, z] in [self.u, b.u] {
            for k in [[x, z], [-z, x]] {
                gap = gap.max(dot(d, k).abs() - self.radius(k) - b.radius(k));
            }
        }
        gap
    }
}
fn number(d: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(p..p + 4)?.try_into().ok()?) as usize)
}
fn string<'a>(d: &'a [u8], p: &mut usize) -> Option<&'a str> {
    let len = number(d, *p)?;
    if len > 1024 {
        return None;
    }
    *p += 4;
    let s = std::str::from_utf8(d.get(*p..*p + len)?).ok()?;
    *p += len;
    Some(s)
}
fn find(d: &[u8], start: usize, pat: &[u8]) -> Option<usize> {
    d.get(start..)?
        .windows(pat.len())
        .position(|w| w == pat)
        .map(|p| p + start)
}
fn parse(d: &[u8]) -> Option<Race> {
    if !d.starts_with(&[25, 0]) {
        return None;
    }
    let head = d.get(..d.len().min(1024 * 1024))?;
    // ACC v25 stores a length-prefixed server name before the tables.
    let server_name = string(head, &mut 50)?;
    // ACC v25 has multiple observed header layouts. Validate the table prefix
    // and vehicle count before accepting an offset.
    let (base, count) = [152, 176, 192].into_iter().find_map(|offset| {
        let p = offset + server_name.len();
        let count = u16::from_le_bytes(head.get(p + 4..p + 6)?.try_into().ok()?) as usize;
        (number(head, p) == Some(123) && (2..=80).contains(&count)).then_some((p, count))
    })?;
    let first_id = u16::from_le_bytes(head.get(base + 6..base + 8)?.try_into().ok()?);
    let id_bytes = |i: usize| first_id.checked_add(i as u16).map(u16::to_le_bytes);
    let marker = head.get(base..base + 8)?;
    let mut r = Race::default();
    let mut numbers = Vec::new();
    let mut pos = base + 8;
    for i in 0..count {
        if i > 0 {
            let id = id_bytes(i)?;
            pos = (pos..(pos + 4096).min(head.len())).find(|&j| {
                head.get(j..j + 2) == Some(&id)
                    && number(head,j+2).is_some_and(|len| len<512)
                    // Empty team names occur online. Check all three strings
                    // and the race number to reject incidental ID bytes.
                    && {
                        let mut p=j+2;
                        (0..3).all(|_|string(head,&mut p).is_some())
                          && number(head,p).is_some_and(|n|(1..=99999).contains(&n))
                    }
            })? + 2;
        }
        let team = string(head, &mut pos)?;
        string(head, &mut pos)?;
        string(head, &mut pos)?;
        let n = number(head, pos)? as i32;
        if !(1..=99999).contains(&n) || r.names.insert(n, team.to_owned()).is_some() {
            return None;
        }
        r.car_ids.insert(n, u16::from_le_bytes(id_bytes(i)?));
        numbers.push(n);
        pos += 4;
    }
    pos = find(head, pos, marker)? + 8;
    for (i, &n) in numbers.iter().enumerate() {
        if i > 0 {
            let [lo, hi] = id_bytes(i)?;
            pos = find(head, pos, &[lo, hi, 1, 0])? + 4;
        } else {
            pos += 2
        }
        let first = string(head, &mut pos)?;
        string(head, &mut pos)?;
        let last = string(head, &mut pos)?;
        r.names
            .insert(n, format!("{first} {last}").trim().to_owned());
    }
    let mut tracks: Vec<Vec<Frame>> = Vec::new();
    for (i, &n) in numbers.iter().enumerate() {
        pos = if i == 0 {
            // Offline files can contain another table with the same prefix.
            let mut start = find(d, pos, marker)?;
            while !number(d, start + 25).is_some_and(|n| (2..=500000).contains(&n))
                || !d
                    .get(start + 9..start + 25)?
                    .chunks_exact(4)
                    .all(|v| (0.1..0.8).contains(&f32::from_le_bytes(v.try_into().unwrap())))
            {
                start = find(d, start + 8, marker)?;
            }
            start + 29
        } else {
            let [lo, hi] = id_bytes(i)?;
            find(d, pos, &[123, 0, 0, 0, lo, hi, 0])? + 27
        };
        let len = number(d, pos - 4)?;
        if !(2..=500000).contains(&len) {
            return None;
        }
        let frames = d.get(pos..pos + 104 * len)?;
        let mut track = Vec::with_capacity(len);
        let mut last = -1.;
        for f in frames.chunks_exact(104) {
            let float = |p: usize| f32::from_le_bytes(f[p..p + 4].try_into().unwrap());
            let t = f64::from_le_bytes(f[96..104].try_into().ok()?);
            let (x, y, z) = (float(0), float(4), float(8));
            let (dx, dz) = (float(20) - float(44), float(28) - float(52));
            let l = (dx * dx + dz * dz).sqrt();
            if l == 0. {
                continue;
            }
            if !(1.5..4.).contains(&l)
                || ![x, y, z].iter().all(|v| v.abs() < 100000.)
                || !(0.0..86400.).contains(&t)
                || t <= last
            {
                return None;
            }
            last = t;
            track.push(Frame {
                p: [x, z],
                u: [dx / l, dz / l],
                y,
                t,
            });
        }
        if track.len() < 2 {
            return None;
        }
        pos += 104 * len;
        for (j, other) in tracks.iter().enumerate() {
            let mut k = 0;
            let mut last_hit = -2.;
            let mut best = 99.;
            for f in &track {
                while k + 1 < other.len() && other[k + 1].t <= f.t {
                    k += 1
                }
                let a = &other[k];
                if k + 1 >= other.len() || f.t < a.t {
                    continue;
                }
                let b = &other[k + 1];
                if b.t - a.t > 0.15 {
                    continue;
                }
                let w = ((f.t - a.t) / (b.t - a.t)) as f32;
                let interp = Frame {
                    p: std::array::from_fn(|m| a.p[m] + w * (b.p[m] - a.p[m])),
                    ..*a
                };
                let gap = f.gap(&interp);
                if gap > 0.08 {
                    continue;
                }
                if f.t - last_hit > 1.0 {
                    if r.items.len() >= 10000 {
                        return None;
                    }
                    r.items.push(Incident {
                        cars: [numbers[j], n],
                        replay: true,
                        note: "Possible contact · verify in replay".into(),
                        ..Default::default()
                    });
                    best = 99.;
                }
                if gap < best {
                    r.items.last_mut()?.ms = (f.t * 1000.).round() as i32;
                    best = gap;
                }
                last_hit = f.t;
            }
        }
        tracks.push(track);
    }
    r.items.sort_by_key(|i| i.ms);
    r.title = server::lfm(server_name).unwrap_or_else(|| server_name.trim().to_owned());
    Some(r)
}
pub fn read(path: &str) -> Result<Race, String> {
    let p = std::path::Path::new(path);
    if !p.extension().is_some_and(|s| s.eq_ignore_ascii_case("rpy")) || !p.is_file() {
        return Err("Select an existing .rpy file".into());
    }
    let mut d = Vec::new();
    let max = 512 * 1024 * 1024;
    std::fs::File::open(p)
        .map_err(|e| e.to_string())?
        .take(max + 1)
        .read_to_end(&mut d)
        .map_err(|e| e.to_string())?;
    if d.len() as u64 > max {
        return Err("Replay exceeds 512 MiB".into());
    }
    let mut r =
        parse(&d).ok_or("Unsupported or incomplete replay (experimental ACC v25 reader)")?;
    let file = p.file_stem().unwrap_or_default().to_string_lossy();
    if r.title.is_empty() {
        r.title = server::lfm(&file).unwrap_or_default()
    }
    r.title = if r.title.is_empty() {
        file.into_owned()
    } else {
        let phase = match file.split('_').nth(2) {
            Some("Q") => "Qualifying · ",
            Some("R") => "Race · ",
            _ => "",
        };
        format!("{} · {phase}{file}", r.title)
    };
    Ok(r)
}
#[test]
fn rejects_short_input() {
    assert!(parse(&[25, 0]).is_none());
}
#[test]
#[ignore = "Set ACC_REPLAY_FIXTURE to the private Red Bull Ring offline replay"]
fn offline_replay() {
    let d = std::fs::read(std::env::var("ACC_REPLAY_FIXTURE").unwrap()).unwrap();
    let r = parse(&d).unwrap();
    assert_eq!(r.names.len(), 23);
    assert_eq!(r.car_ids.get(&969), Some(&19));
    for (n, t) in [(111, 374000), (20, 418600)] {
        assert!(
            r.items
                .iter()
                .any(|i| i.cars.contains(&969) && i.cars.contains(&n) && (i.ms - t).abs() < 500)
        );
    }
}

#[test]
#[ignore = "Set ACC_PRACTICE_FIXTURE to the private Misano practice replay"]
fn online_practice() {
    let r = read(&std::env::var("ACC_PRACTICE_FIXTURE").unwrap()).unwrap();
    assert_eq!(r.names.len(), 7);
    assert_eq!(r.car_ids.get(&90), Some(&1001));
    assert!(r.title.contains("#LFMPREU"));
    assert!(r.items.is_empty());
}
