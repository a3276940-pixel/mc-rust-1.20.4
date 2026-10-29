//! Which sections can be seen from the camera at all, before frustum culling: vanilla's
//! `SectionOcclusionGraph` ("smart cull") over each section's face-to-face visibility.
//!
//! From the camera's section it walks to neighbouring sections, entering one only when a face
//! it came in through can see the face it leaves by, never stepping back against a direction
//! already taken, and, for sections more than 60 blocks out, only when the line back to the
//! camera crosses sections already reached.

use std::collections::{HashMap, VecDeque};

/// Section key: (chunk x, section y, chunk z).
pub type Key = (i32, i32, i32);

/// Faces in vanilla's `Direction` order (down, up, north, south, west, east).
const STEPS: [(i32, i32, i32); 6] = [
    (0, -1, 0),
    (0, 1, 0),
    (0, 0, -1),
    (0, 0, 1),
    (-1, 0, 0),
    (1, 0, 0),
];

fn opposite(d: usize) -> usize {
    d ^ 1
}

/// A chunk column whose sections have been meshed.
pub struct Column {
    pub min_sy: i32,
    /// Face visibility per section from `min_sy` up (`mc_mesh::mesher::visibility`).
    pub vis: Vec<u64>,
}

impl Column {
    fn vis(&self, sy: i32) -> Option<u64> {
        usize::try_from(sy - self.min_sy)
            .ok()
            .and_then(|i| self.vis.get(i))
            .copied()
    }
}

#[derive(Clone, Copy)]
struct Node {
    /// Faces it was entered through.
    sources: u8,
    /// Every direction taken on the way here.
    directions: u8,
}

/// `ChunkTrackingView.isWithinDistance(..., false)`: chunk distance check of the view area.
fn in_view_distance(cx: i32, cz: i32, distance: i32, x: i32, z: i32) -> bool {
    let n = ((x - cx).abs() - 1).max(0) as i64;
    let o = ((z - cz).abs() - 1).max(0) as i64;
    let p = n.max(o);
    let q = n.min(o);
    q * q + p * p < (distance as i64) * (distance as i64)
}
/// The sections reachable from `camera` (block coordinates) within `distance` chunks, in the
/// order the walk reaches them.
pub fn visible(columns: &HashMap<(i32, i32), Column>, camera: [f64; 3], distance: i32) -> Vec<Key> {
    let cam_sec = [
        (camera[0] / 16.0).floor() as i32,
        (camera[1] / 16.0).floor() as i32,
        (camera[2] / 16.0).floor() as i32,
    ];
    let cam_block = [cam_sec[0] * 16, cam_sec[1] * 16, cam_sec[2] * 16];
    let center = [cam_block[0] + 8, cam_block[1] + 8, cam_block[2] + 8];
    let mut order = Vec::new();
    // The world's vertical extent, from any column.
    let Some(any) = columns.values().next() else {
        return order;
    };
    let (min_sy, max_sy) = (any.min_sy, any.min_sy + any.vis.len() as i32 - 1);
    // Dense grids around the camera: columns out to the view distance plus their neighbours,
    // and a node per section.
    let r = distance + 1;
    let w = (2 * r + 1) as usize;
    let h = (max_sy - min_sy + 1) as usize;
    let col_index = |x: i32, z: i32| -> Option<usize> {
        let (dx, dz) = (x - cam_sec[0] + r, z - cam_sec[2] + r);
        (dx >= 0 && dz >= 0 && (dx as usize) < w && (dz as usize) < w)
            .then(|| dz as usize * w + dx as usize)
    };
    let mut cols: Vec<Option<&Column>> = vec![None; w * w];
    for dz in -r..=r {
        for dx in -r..=r {
            let (x, z) = (cam_sec[0] + dx, cam_sec[2] + dz);
            cols[col_index(x, z).unwrap()] = columns.get(&(x, z));
        }
    }
    let node_index = |k: Key| -> Option<usize> {
        col_index(k.0, k.2)
            .filter(|_| (min_sy..=max_sy).contains(&k.1))
            .map(|c| (k.1 - min_sy) as usize * w * w + c)
    };
    let mut nodes: Vec<Option<Node>> = vec![None; w * w * h];
    let has_neighbors = |k: Key| {
        [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .all(|(dx, dz)| col_index(k.0 + dx, k.2 + dz).is_some_and(|i| cols[i].is_some()))
    };
    let vis_of = |k: Key| {
        col_index(k.0, k.2)
            .and_then(|i| cols[i])
            .and_then(|c| c.vis(k.1))
            .unwrap_or(0)
    };
    let mut queue: VecDeque<Key> = VecDeque::new();
    // initializeQueueForFullUpdate.
    if (min_sy..=max_sy).contains(&cam_sec[1]) {
        let k = (cam_sec[0], cam_sec[1], cam_sec[2]);
        nodes[node_index(k).unwrap()] = Some(Node {
            sources: 0,
            directions: 0,
        });
        queue.push_back(k);
    } else {
        // Above or below the world: start from the nearest layer, as if entering it.
        let above = cam_sec[1] > max_sy;
        let sy = if above { max_sy } else { min_sy };
        let mut start = Vec::new();
        for l in -distance..=distance {
            for m in -distance..=distance {
                let k = (cam_sec[0] + l, sy, cam_sec[2] + m);
                if !in_view_distance(cam_sec[0], cam_sec[2], distance, k.0, k.2)
                    || cols[col_index(k.0, k.2).unwrap()].is_none()
                {
                    continue;
                }
                let d = if above { 0 } else { 1 };
                let mut dirs = 1 << d;
                dirs |= match l.signum() {
                    1 => 1 << 5,
                    -1 => 1 << 4,
                    _ => 0,
                };
                dirs |= match m.signum() {
                    1 => 1 << 3,
                    -1 => 1 << 2,
                    _ => 0,
                };
                start.push((
                    k,
                    Node {
                        sources: 1 << d,
                        directions: dirs,
                    },
                ));
            }
        }
        let dist2 = |k: Key| {
            let c = [
                k.0 * 16 + 8 - cam_block[0],
                k.1 * 16 + 8 - (camera[1].floor() as i32),
                k.2 * 16 + 8 - cam_block[2],
            ];
            (c[0] as i64).pow(2) + (c[1] as i64).pow(2) + (c[2] as i64).pow(2)
        };
        start.sort_by_key(|s| dist2(s.0));
        for (k, n) in start {
            nodes[node_index(k).unwrap()] = Some(n);
            queue.push_back(k);
        }
    }
    // runUpdates.
    while let Some(k) = queue.pop_front() {
        order.push(k);
        let node = nodes[node_index(k).unwrap()].unwrap();
        let origin = [k.0 * 16, k.1 * 16, k.2 * 16];
        let far = (0..3).any(|a| (origin[a] - cam_block[a]).abs() > 60);
        let vis = vis_of(k);
        for (d, step) in STEPS.iter().enumerate() {
            let n = (k.0 + step.0, k.1 + step.1, k.2 + step.2);
            // getRelativeFrom: inside the view distance and the world.
            if !in_view_distance(cam_sec[0], cam_sec[2], distance, n.0, n.2)
                || (n.1 * 16 - cam_block[1]).abs() > distance * 16
            {
                continue;
            }
            let Some(ni) = node_index(n) else { continue };
            if node.directions >> opposite(d) & 1 != 0 {
                continue;
            }
            if node.sources != 0 {
                let seen = (0..6)
                    .any(|j| node.sources >> j & 1 != 0 && vis >> (opposite(j) * 6 + d) & 1 != 0);
                if !seen {
                    continue;
                }
            }
            if far {
                // The neighbour's corner nearest the camera, stepped back towards the camera a
                // section diagonal at a time: every section on the way must be reached already.
                let no = [n.0 * 16, n.1 * 16, n.2 * 16];
                let axis = match d {
                    0 | 1 => 1,
                    2 | 3 => 2,
                    _ => 0,
                };
                let corner: [f64; 3] = std::array::from_fn(|a| {
                    let towards = if a == axis {
                        center[a] > no[a]
                    } else {
                        center[a] < no[a]
                    };
                    (no[a] + if towards { 16 } else { 0 }) as f64
                });
                let mut p = corner;
                let delta = [camera[0] - p[0], camera[1] - p[1], camera[2] - p[2]];
                let len = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
                // CEILED_SECTION_DIAGONAL = ceil(sqrt(3) * 16) = 28.
                let stepv = delta.map(|c| c / len * 28.0);
                let mut ok = true;
                while (0..3).map(|a| (camera[a] - p[a]).powi(2)).sum::<f64>() > 3600.0 {
                    p = [p[0] + stepv[0], p[1] + stepv[1], p[2] + stepv[2]];
                    let sy = (p[1] / 16.0).floor() as i32;
                    if sy > max_sy || sy < min_sy {
                        break;
                    }
                    let s = (
                        (p[0] / 16.0).floor() as i32,
                        sy,
                        (p[2] / 16.0).floor() as i32,
                    );
                    if !node_index(s).is_some_and(|i| nodes[i].is_some()) {
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    continue;
                }
            }
            match &mut nodes[ni] {
                Some(existing) => existing.sources |= 1 << d,
                slot @ None => {
                    *slot = Some(Node {
                        sources: 1 << d,
                        directions: node.directions | 1 << d,
                    });
                    // Sections of chunks still waiting for neighbours aren't walked through.
                    if has_neighbors(n) {
                        queue.push_back(n);
                    }
                }
            }
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: u64 = (1 << 36) - 1;

    fn world(r: i32, vis: impl Fn(i32, i32, i32) -> u64) -> HashMap<(i32, i32), Column> {
        let mut m = HashMap::new();
        for x in -r..=r {
            for z in -r..=r {
                m.insert(
                    (x, z),
                    Column {
                        min_sy: 0,
                        vis: (0..8).map(|y| vis(x, y, z)).collect(),
                    },
                );
            }
        }
        m
    }

    #[test]
    fn open_world_reaches_everything_in_range() {
        let w = world(6, |_, _, _| ALL);
        let v = visible(&w, [8.0, 40.0, 8.0], 4);
        assert!(v.contains(&(0, 2, 0)) && v.contains(&(3, 5, 0)) && v.contains(&(0, 0, -3)));
        assert!(!v.contains(&(6, 2, 0)), "outside the view distance");
        // getRelativeFrom also stops more than view distance x 16 blocks above or below.
        assert!(!v.contains(&(0, 7, 0)));
    }

    #[test]
    fn solid_ground_hides_what_is_below() {
        // Sections 0..=3 solid all through, open above.
        let w = world(6, |_, y, _| if y <= 3 { 0 } else { ALL });
        let v = visible(&w, [8.0, 100.0, 8.0], 4);
        // The top solid layer is reached (its faces are drawn), nothing beneath it.
        assert!(v.contains(&(0, 3, 0)) && v.contains(&(2, 3, 1)));
        assert!(
            !v.iter().any(|k| k.1 < 3),
            "{:?}",
            v.iter().filter(|k| k.1 < 3).take(3).collect::<Vec<_>>()
        );
    }

    #[test]
    fn cave_sees_only_through_its_openings() {
        // Inside a closed solid world, the camera's own section is open (a cave room).
        let w = world(6, |x, y, z| if (x, y, z) == (0, 2, 0) { ALL } else { 0 });
        let v = visible(&w, [8.0, 40.0, 8.0], 4);
        // Only the room and its six walls.
        assert_eq!(v.len(), 7, "{v:?}");
    }
}
