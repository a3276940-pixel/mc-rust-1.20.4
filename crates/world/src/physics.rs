//! Per-state collision/outline shapes, fluid levels and flags, and per-block movement
//! constants, generated from the game by `tools/extract-physics` (see its README). Decoded
//! once on first use.

use crate::BlockState;
use std::sync::OnceLock;

static DATA: &[u8] = include_bytes!("physics.bin");

/// A vanilla `VoxelShape` in block-local coordinates: the voxel grid (cell boundaries per axis
/// and which cells are full) that collision runs on, plus `toAabbs()` for ray tests.
#[derive(Debug, PartialEq)]
pub struct Shape {
    /// Cell boundaries per axis (x, y, z); `coords[a].len()` is the cell count plus one.
    pub coords: [Vec<f64>; 3],
    full: Vec<u8>,
    /// Boxes as (min x, min y, min z, max x, max y, max z), in vanilla's order.
    pub boxes: Vec<[f64; 6]>,
}

impl Shape {
    /// Number of cells along an axis.
    pub fn size(&self, axis: usize) -> usize {
        self.coords[axis].len() - 1
    }

    /// Whether cell (x, y, z) is full. Out-of-range cells are empty (`isFullWide`).
    pub fn is_full(&self, x: i32, y: i32, z: i32) -> bool {
        let (nx, ny, nz) = (
            self.size(0) as i32,
            self.size(1) as i32,
            self.size(2) as i32,
        );
        if x < 0 || y < 0 || z < 0 || x >= nx || y >= ny || z >= nz {
            return false;
        }
        let i = ((x * ny + y) * nz + z) as usize;
        self.full[i >> 3] >> (i & 7) & 1 != 0
    }

    pub fn is_empty(&self) -> bool {
        self.boxes.is_empty()
    }

    /// The full unit cube (`Shapes.block()`).
    pub fn is_block(&self) -> bool {
        self.boxes == [[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
    }
}

/// Per-state flags.
pub mod flags {
    pub const REPLACEABLE: u8 = 1;
    pub const REQUIRES_TOOL: u8 = 2;
    /// Collision reaches outside the block's own cell (fences, walls, ...).
    pub const LARGE_COLLISION: u8 = 4;
    pub const AIR: u8 = 8;
    pub const BLOCKS_MOTION: u8 = 16;
    /// The collision shape is moved by the block's position-dependent offset (bamboo, dripstone).
    pub const OFFSET_COLLISION: u8 = 32;
    /// The outline shape is moved by the offset (flowers, grass, bamboo, ...).
    pub const OFFSET_OUTLINE: u8 = 64;
    pub const SUFFOCATING: u8 = 128;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FluidKind {
    Water,
    Lava,
}

/// A block state's fluid (`FluidState`): 1..=8 amount, source or flowing, falling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fluid {
    pub kind: FluidKind,
    pub amount: u8,
    pub falling: bool,
    pub source: bool,
}

impl Fluid {
    /// `FluidState.getOwnHeight()`: amount / 9.
    pub fn own_height(&self) -> f32 {
        self.amount as f32 / 9.0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct StatePhysics {
    pub collision: u16,
    pub outline: u16,
    pub flags: u8,
    fluid: u8,
    pub light_emission: u8,
    /// Sturdy faces, bit = direction (down, up, north, south, west, east).
    pub sturdy: u8,
    render: u16,
}

/// Per-state rendering flags (`BlockStateBase` predicates).
pub mod render_flags {
    pub const VIEW_BLOCKING: u8 = 1;
    pub const SOLID_RENDER: u8 = 2;
    /// `isCollisionShapeFullBlock`.
    pub const COLLISION_FULL: u8 = 4;
    /// `emissiveRendering`: drawn at full brightness.
    pub const EMISSIVE: u8 = 8;
    pub const CAN_OCCLUDE: u8 = 16;
    /// `getSeed` uses the lower half's position (two-block plants and doors).
    pub const SEED_LOWER_HALF: u8 = 32;
    /// `isSolid()` (the legacy "solid material" test fluids use for their height).
    pub const LEGACY_SOLID: u8 = 64;
}

/// Which `Block.skipRendering` override a block has: its faces against a matching neighbour
/// aren't drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipRule {
    None,
    /// Glass, ice, slime, honey, powder snow: against the same block.
    SameBlock,
    /// Panes and bars: vertically against the same block, horizontally when both connect.
    Pane,
    /// Mangrove roots: vertically against the same block.
    SameBlockVertical,
}

/// Rendering facts, shared by many states.
#[derive(Clone, Copy, Debug)]
pub struct RenderInfo {
    pub light_block: u8,
    pub flags: u8,
    pub skip: SkipRule,
    /// `getShadeBrightness`: 0.2 for full-collision blocks, 1.0 otherwise.
    pub shade_brightness: f32,
    /// Face occlusion shape per direction, an index into [`Physics::face_masks`].
    pub face_masks: [u16; 6],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffsetType {
    None,
    Xz,
    Xyz,
}

#[derive(Clone, Copy, Debug)]
pub struct BlockPhysics {
    pub friction: f32,
    pub speed_factor: f32,
    pub jump_factor: f32,
    pub destroy_time: f32,
    pub explosion_resistance: f32,
    pub offset: OffsetType,
    pub max_horizontal_offset: f32,
    pub max_vertical_offset: f32,
}

pub struct Physics {
    pub shapes: Vec<Shape>,
    pub states: Vec<StatePhysics>,
    pub blocks: Vec<BlockPhysics>,
    pub render: Vec<RenderInfo>,
    /// Face occlusion shapes rasterised to 16x16 cells: bit `c * 16 + b`, b and c being the
    /// face's other axes in x, y, z order.
    pub face_masks: Vec<[u8; 32]>,
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let v: [u8; N] = self.b[self.i..self.i + N]
            .try_into()
            .expect("physics.bin truncated");
        self.i += N;
        v
    }
    fn u8(&mut self) -> u8 {
        self.take::<1>()[0]
    }
    fn u16(&mut self) -> u16 {
        u16::from_be_bytes(self.take())
    }
    fn u32(&mut self) -> u32 {
        u32::from_be_bytes(self.take())
    }
    fn f32(&mut self) -> f32 {
        f32::from_be_bytes(self.take())
    }
    fn f64(&mut self) -> f64 {
        f64::from_be_bytes(self.take())
    }
}

fn decode(b: &[u8]) -> Physics {
    let mut r = Reader { b, i: 0 };
    assert_eq!(&r.take::<4>(), b"MCPH", "physics.bin magic");
    assert_eq!(r.u32(), 2, "physics.bin version");
    let shapes = (0..r.u32())
        .map(|_| {
            let coords: [Vec<f64>; 3] = std::array::from_fn(|_| {
                let n = r.u8() as usize;
                (0..=n).map(|_| r.f64()).collect()
            });
            let cells = (coords[0].len() - 1) * (coords[1].len() - 1) * (coords[2].len() - 1);
            let full = (0..cells.div_ceil(8)).map(|_| r.u8()).collect();
            let boxes = (0..r.u8())
                .map(|_| std::array::from_fn(|_| r.f64()))
                .collect();
            Shape {
                coords,
                full,
                boxes,
            }
        })
        .collect();
    let states = (0..r.u32())
        .map(|_| StatePhysics {
            collision: r.u16(),
            outline: r.u16(),
            flags: r.u8(),
            fluid: r.u8(),
            light_emission: r.u8(),
            sturdy: r.u8(),
            render: r.u16(),
        })
        .collect();
    let blocks = (0..r.u32())
        .map(|_| BlockPhysics {
            friction: r.f32(),
            speed_factor: r.f32(),
            jump_factor: r.f32(),
            destroy_time: r.f32(),
            explosion_resistance: r.f32(),
            offset: match r.u8() {
                1 => OffsetType::Xz,
                2 => OffsetType::Xyz,
                _ => OffsetType::None,
            },
            max_horizontal_offset: r.f32(),
            max_vertical_offset: r.f32(),
        })
        .collect();
    let render = (0..r.u32())
        .map(|_| RenderInfo {
            light_block: r.u8(),
            flags: r.u8(),
            skip: match r.u8() {
                1 => SkipRule::SameBlock,
                2 => SkipRule::Pane,
                3 => SkipRule::SameBlockVertical,
                _ => SkipRule::None,
            },
            shade_brightness: r.f32(),
            face_masks: std::array::from_fn(|_| r.u16()),
        })
        .collect();
    let face_masks = (0..r.u32()).map(|_| r.take::<32>()).collect();
    assert_eq!(r.i, b.len(), "physics.bin has trailing data");
    Physics {
        shapes,
        states,
        blocks,
        render,
        face_masks,
    }
}

pub fn physics() -> &'static Physics {
    static P: OnceLock<Physics> = OnceLock::new();
    P.get_or_init(|| decode(DATA))
}

impl BlockState {
    fn phys(self) -> &'static StatePhysics {
        let p = physics();
        p.states.get(self.0 as usize).unwrap_or(&p.states[0])
    }

    /// Collision shape without the position offset (see [`BlockState::offset_at`]).
    pub fn collision_shape(self) -> &'static Shape {
        &physics().shapes[self.phys().collision as usize]
    }

    /// Outline (selection) shape without the position offset.
    pub fn outline_shape(self) -> &'static Shape {
        &physics().shapes[self.phys().outline as usize]
    }

    pub fn has_flag(self, flag: u8) -> bool {
        self.phys().flags & flag != 0
    }

    pub fn fluid(self) -> Option<Fluid> {
        let f = self.phys().fluid;
        let kind = match f >> 4 & 3 {
            1 => FluidKind::Water,
            2 => FluidKind::Lava,
            _ => return None,
        };
        Some(Fluid {
            kind,
            amount: f & 15,
            falling: f & 64 != 0,
            source: f & 128 != 0,
        })
    }

    /// `isFaceSturdy` for a direction index (down, up, north, south, west, east).
    pub fn is_face_sturdy(self, dir: usize) -> bool {
        self.phys().sturdy >> dir & 1 != 0
    }

    pub fn light_emission(self) -> u8 {
        self.phys().light_emission
    }

    pub fn render_info(self) -> &'static RenderInfo {
        &physics().render[self.phys().render as usize]
    }

    pub fn has_render_flag(self, flag: u8) -> bool {
        self.render_info().flags & flag != 0
    }

    /// `getLightBlock`: how much light the block absorbs (0..=15).
    pub fn light_block(self) -> u8 {
        self.render_info().light_block
    }

    /// `getFaceOcclusionShape` for a direction index (down, up, north, south, west, east).
    pub fn face_mask(self, dir: usize) -> &'static [u8; 32] {
        &physics().face_masks[self.render_info().face_masks[dir] as usize]
    }

    pub fn block_physics(self) -> &'static BlockPhysics {
        let p = physics();
        p.blocks.get(self.block_id()).unwrap_or(&p.blocks[0])
    }

    /// The position-dependent model offset (`BlockBehaviour.OffsetType`), applied to the
    /// outline and, for some blocks, the collision shape.
    pub fn offset_at(self, x: i32, z: i32) -> [f64; 3] {
        let b = self.block_physics();
        if b.offset == OffsetType::None {
            return [0.0; 3];
        }
        let seed = get_seed(x, 0, z);
        let h = b.max_horizontal_offset as f64;
        let ox = ((((seed & 15) as f32 / 15.0) as f64 - 0.5) * 0.5).clamp(-h, h);
        let oz = ((((seed >> 8 & 15) as f32 / 15.0) as f64 - 0.5) * 0.5).clamp(-h, h);
        let oy = if b.offset == OffsetType::Xyz {
            (((seed >> 4 & 15) as f32 / 15.0) as f64 - 1.0) * b.max_vertical_offset as f64
        } else {
            0.0
        };
        [ox, oy, oz]
    }
}

/// `Mth.getSeed`: Java int multiply (wrapping) widened to long, then long arithmetic.
pub fn get_seed(x: i32, y: i32, z: i32) -> i64 {
    let mut i = (x.wrapping_mul(3129871) as i64) ^ (z as i64).wrapping_mul(116129781) ^ y as i64;
    i = i
        .wrapping_mul(i)
        .wrapping_mul(42317861)
        .wrapping_add(i.wrapping_mul(11));
    i >> 16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(name: &str, props: &[(&str, &str)]) -> BlockState {
        BlockState::from_name(name, props).unwrap()
    }

    #[test]
    fn decodes_and_matches_registry() {
        let p = physics();
        assert_eq!(p.states.len() as u32, crate::registry::state_count());
        assert_eq!(p.blocks.len(), crate::registry::blocks().len());
        assert!(BlockState::AIR.collision_shape().is_empty());
        assert!(BlockState::AIR.has_flag(flags::AIR | flags::REPLACEABLE));
        assert!(st("stone", &[]).collision_shape().is_block());
        assert!(st("stone", &[]).is_face_sturdy(1));
        assert!(st("short_grass", &[]).collision_shape().is_empty());
        assert!(st("short_grass", &[]).has_flag(flags::REPLACEABLE));
    }

    #[test]
    fn known_shapes() {
        let slab = st("oak_slab", &[("type", "bottom")]).collision_shape();
        assert_eq!(slab.boxes, vec![[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]]);
        // Fences collide 1.5 blocks high and reach outside their cell.
        let fence = st(
            "oak_fence",
            &[
                ("north", "false"),
                ("east", "false"),
                ("south", "false"),
                ("west", "false"),
            ],
        );
        assert_eq!(
            fence.collision_shape().boxes,
            vec![[0.375, 0.0, 0.375, 0.625, 1.5, 0.625]]
        );
        assert!(fence.has_flag(flags::LARGE_COLLISION));
        // Soul sand is 14/16 high for collision but a full block outline.
        let soul = st("soul_sand", &[]);
        assert_eq!(
            soul.collision_shape().boxes,
            vec![[0.0, 0.0, 0.0, 1.0, 0.875, 1.0]]
        );
        assert!(soul.outline_shape().is_block());
        assert_eq!(soul.block_physics().speed_factor, 0.4);
        assert_eq!(st("ice", &[]).block_physics().friction, 0.98);
        assert_eq!(st("honey_block", &[]).block_physics().jump_factor, 0.5);
        assert_eq!(st("stone", &[]).block_physics().friction, 0.6);
        assert_eq!(st("obsidian", &[]).block_physics().destroy_time, 50.0);
    }

    #[test]
    fn render_info() {
        use render_flags::*;
        let stone = st("stone", &[]);
        assert!(stone.has_render_flag(VIEW_BLOCKING | SOLID_RENDER | COLLISION_FULL | CAN_OCCLUDE));
        assert_eq!(
            (stone.light_block(), stone.render_info().shade_brightness),
            (15, 0.2)
        );
        assert!(stone.face_mask(1).iter().all(|&b| b == 0xFF));
        // Glass lets light through, never blocks the view, and isn't darkened by AO.
        let glass = st("glass", &[]);
        assert_eq!(
            (glass.light_block(), glass.render_info().shade_brightness),
            (0, 1.0)
        );
        assert!(!glass.has_render_flag(VIEW_BLOCKING) && !glass.has_render_flag(CAN_OCCLUDE));
        assert_eq!(glass.render_info().skip, SkipRule::SameBlock);
        assert_eq!(
            st(
                "glass_pane",
                &[
                    ("east", "false"),
                    ("north", "false"),
                    ("south", "false"),
                    ("waterlogged", "false"),
                    ("west", "false")
                ]
            )
            .render_info()
            .skip,
            SkipRule::Pane
        );
        // Leaves dim light by one level and darken AO, but don't occlude.
        let leaves = st(
            "oak_leaves",
            &[
                ("distance", "7"),
                ("persistent", "false"),
                ("waterlogged", "false"),
            ],
        );
        assert_eq!(
            (leaves.light_block(), leaves.render_info().shade_brightness),
            (1, 0.2)
        );
        assert!(!leaves.has_render_flag(CAN_OCCLUDE));
        // A bottom slab covers its whole bottom face and the lower half of its sides.
        let slab = st(
            "stone_slab",
            &[("type", "bottom"), ("waterlogged", "false")],
        );
        assert!(slab.face_mask(0).iter().all(|&b| b == 0xFF));
        assert!(slab.face_mask(1).iter().all(|&b| b == 0));
        let north = slab.face_mask(2);
        assert!(north[..16].iter().all(|&b| b == 0xFF) && north[16..].iter().all(|&b| b == 0));
        assert!(st("magma_block", &[]).has_render_flag(EMISSIVE));
        assert!(st("tall_grass", &[("half", "upper")]).has_render_flag(SEED_LOWER_HALF));
    }

    #[test]
    fn fluids() {
        let w = st("water", &[("level", "0")]).fluid().unwrap();
        assert_eq!(
            (w.kind, w.amount, w.source, w.falling),
            (FluidKind::Water, 8, true, false)
        );
        let f = st("water", &[("level", "9")]).fluid().unwrap();
        assert_eq!((f.amount, f.source, f.falling), (8, false, true));
        let l = st("lava", &[("level", "3")]).fluid().unwrap();
        assert_eq!((l.kind, l.amount), (FluidKind::Lava, 5));
        let logged = st("oak_slab", &[("type", "bottom"), ("waterlogged", "true")])
            .fluid()
            .unwrap();
        assert!(logged.source);
        assert_eq!(st("stone", &[]).fluid(), None);
    }

    #[test]
    fn offsets_follow_vanilla_seed() {
        // Mth.getSeed(0, 0, 0) == 0, so the offset there is the minimum in both axes.
        assert_eq!(get_seed(0, 0, 0), 0);
        let grass = st("short_grass", &[]);
        // Grass uses the XYZ offset: it also sinks by up to 0.2 (a float widened to double).
        assert_eq!(grass.offset_at(0, 0), [-0.25, -(0.2f32 as f64), -0.25]);
        assert_eq!(st("poppy", &[]).offset_at(0, 0), [-0.25, 0.0, -0.25]);
        // Grass is drawn offset but its outline stays put (TallGrassBlock returns a fixed shape);
        // flowers move theirs. Only bamboo and pointed dripstone move their collision.
        assert!(!grass.has_flag(flags::OFFSET_OUTLINE));
        assert!(st("poppy", &[]).has_flag(flags::OFFSET_OUTLINE));
        assert!(!st("poppy", &[]).has_flag(flags::OFFSET_COLLISION));
        assert!(st(
            "bamboo",
            &[("age", "0"), ("leaves", "none"), ("stage", "0")]
        )
        .has_flag(flags::OFFSET_COLLISION));
        assert_eq!(st("stone", &[]).offset_at(5, 9), [0.0; 3]);
    }
}
