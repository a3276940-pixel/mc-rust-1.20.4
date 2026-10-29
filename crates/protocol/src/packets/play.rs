//! Play state, protocol 765. Only what is needed to join and stay connected is decoded.

use super::config::{AddResourcePack, RemoveResourcePack, ResourcePackResponse};
use super::{
    empty_packet, packet_enum, scalar_packet, wrapper_packet, ClientInformation, Packet,
    PluginMessage,
};
use crate::codec::{BlockPos, Reader, Result, Writer};
use crate::nbt::{self, Nbt};

// ---- Clientbound ----

// World-update packets whose bodies are parsed by mc-world rather than here.
pub const BLOCK_UPDATE_ID: i32 = 0x09;
pub const UPDATE_LIGHT_ID: i32 = 0x28;
pub const UPDATE_SECTION_BLOCKS_ID: i32 = 0x47;

empty_packet!(BundleDelimiter, 0x00);
scalar_packet!(ChunkBatchFinished(i32), 0x0C, varint);

// Acknowledge Block Change: the server has processed our actions up to this sequence.
scalar_packet!(BlockChangedAck(i32), 0x05, varint);
empty_packet!(ChunkBatchStart, 0x0D);
wrapper_packet!(CPluginMessage(PluginMessage), 0x18);

#[derive(Debug, Clone, PartialEq)]
pub struct Disconnect {
    pub reason: Option<Nbt>,
}

impl Packet for Disconnect {
    const ID: i32 = 0x1B;
    fn encode(&self, w: &mut Writer) {
        nbt::write_network(&mut w.buf, self.reason.as_ref());
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(Disconnect {
            reason: nbt::read_network(r)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnloadChunk {
    pub x: i32,
    pub z: i32,
}

impl Packet for UnloadChunk {
    const ID: i32 = 0x1F;
    // Encoded as a ChunkPos long read big-endian: z first, then x.
    fn encode(&self, w: &mut Writer) {
        w.i32(self.z).i32(self.x);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let z = r.i32()?;
        let x = r.i32()?;
        Ok(UnloadChunk { x, z })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GameEvent {
    pub event: u8,
    pub value: f32,
}

impl GameEvent {
    pub const CHANGE_GAME_MODE: u8 = 3;
    pub const WAIT_FOR_CHUNKS: u8 = 13;
}

impl Packet for GameEvent {
    const ID: i32 = 0x20;
    fn encode(&self, w: &mut Writer) {
        w.u8(self.event).f32(self.value);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(GameEvent {
            event: r.u8()?,
            value: r.f32()?,
        })
    }
}

scalar_packet!(CKeepAlive(i64), 0x24, i64);

/// Chunk Data and Update Light. The body after the coordinates is kept raw; the world
/// module parses it (step 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkData {
    pub x: i32,
    pub z: i32,
    pub data: Vec<u8>,
}

impl Packet for ChunkData {
    const ID: i32 = 0x25;
    fn encode(&self, w: &mut Writer) {
        w.i32(self.x).i32(self.z).bytes(&self.data);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(ChunkData {
            x: r.i32()?,
            z: r.i32()?,
            data: r.rest().to_vec(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeathLocation {
    pub dimension: String,
    pub pos: BlockPos,
}

fn read_death(r: &mut Reader) -> Result<Option<DeathLocation>> {
    r.option(|r| {
        Ok(DeathLocation {
            dimension: r.identifier()?,
            pos: r.position_packed()?,
        })
    })
}

fn write_death(w: &mut Writer, d: &Option<DeathLocation>) {
    w.option(d.as_ref(), |w, d| {
        w.string(&d.dimension).position_packed(d.pos);
    });
}

/// Fields shared by Login (play) and Respawn ("CommonPlayerSpawnInfo").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnInfo {
    pub dimension_type: String,
    pub dimension_name: String,
    pub hashed_seed: i64,
    pub game_mode: u8,
    pub previous_game_mode: i8,
    pub is_debug: bool,
    pub is_flat: bool,
    pub death_location: Option<DeathLocation>,
    pub portal_cooldown: i32,
}

impl SpawnInfo {
    fn encode(&self, w: &mut Writer) {
        w.string(&self.dimension_type)
            .string(&self.dimension_name)
            .i64(self.hashed_seed)
            .u8(self.game_mode)
            .i8(self.previous_game_mode)
            .bool(self.is_debug)
            .bool(self.is_flat);
        write_death(w, &self.death_location);
        w.varint(self.portal_cooldown);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SpawnInfo {
            dimension_type: r.identifier()?,
            dimension_name: r.identifier()?,
            hashed_seed: r.i64()?,
            game_mode: r.u8()?,
            previous_game_mode: r.i8()?,
            is_debug: r.bool()?,
            is_flat: r.bool()?,
            death_location: read_death(r)?,
            portal_cooldown: r.varint()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    pub entity_id: i32,
    pub hardcore: bool,
    pub dimensions: Vec<String>,
    pub max_players: i32,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub reduced_debug_info: bool,
    pub enable_respawn_screen: bool,
    pub limited_crafting: bool,
    pub spawn: SpawnInfo,
}

impl Packet for Login {
    const ID: i32 = 0x29;
    fn encode(&self, w: &mut Writer) {
        w.i32(self.entity_id)
            .bool(self.hardcore)
            .varint(self.dimensions.len() as i32);
        for d in &self.dimensions {
            w.string(d);
        }
        w.varint(self.max_players)
            .varint(self.view_distance)
            .varint(self.simulation_distance)
            .bool(self.reduced_debug_info)
            .bool(self.enable_respawn_screen)
            .bool(self.limited_crafting);
        self.spawn.encode(w);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let entity_id = r.i32()?;
        let hardcore = r.bool()?;
        let n = r.len("dimensions", 4096)?;
        let dimensions = (0..n).map(|_| r.identifier()).collect::<Result<_>>()?;
        Ok(Login {
            entity_id,
            hardcore,
            dimensions,
            max_players: r.varint()?,
            view_distance: r.varint()?,
            simulation_distance: r.varint()?,
            reduced_debug_info: r.bool()?,
            enable_respawn_screen: r.bool()?,
            limited_crafting: r.bool()?,
            spawn: SpawnInfo::decode(r)?,
        })
    }
}

scalar_packet!(Ping(i32), 0x33, i32);

/// Player Abilities (clientbound): invulnerable 0x01, flying 0x02, may fly 0x04, instabuild
/// 0x08; fly speed (0.05 default) and walk speed (field-of-view modifier, 0.1 default).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CPlayerAbilities {
    pub flags: u8,
    pub flying_speed: f32,
    pub walking_speed: f32,
}

impl CPlayerAbilities {
    pub const INVULNERABLE: u8 = 0x01;
    pub const FLYING: u8 = 0x02;
    pub const MAY_FLY: u8 = 0x04;
    pub const INSTABUILD: u8 = 0x08;
}

impl Packet for CPlayerAbilities {
    const ID: i32 = 0x36;
    fn encode(&self, w: &mut Writer) {
        w.u8(self.flags)
            .f32(self.flying_speed)
            .f32(self.walking_speed);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(CPlayerAbilities {
            flags: r.u8()?,
            flying_speed: r.f32()?,
            walking_speed: r.f32()?,
        })
    }
}

/// Spawn Entity (players too, since 1.20.2). Angles are 1/256 of a turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnEntity {
    pub id: i32,
    pub uuid: u128,
    pub kind: i32,
    pub pos: [f64; 3],
    pub pitch: u8,
    pub yaw: u8,
    pub head_yaw: u8,
    pub data: i32,
    pub velocity: [i16; 3],
}

impl Packet for SpawnEntity {
    const ID: i32 = 0x01;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.id)
            .uuid(self.uuid)
            .varint(self.kind)
            .f64(self.pos[0])
            .f64(self.pos[1])
            .f64(self.pos[2]);
        w.u8(self.pitch)
            .u8(self.yaw)
            .u8(self.head_yaw)
            .varint(self.data);
        w.i16(self.velocity[0])
            .i16(self.velocity[1])
            .i16(self.velocity[2]);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SpawnEntity {
            id: r.varint()?,
            uuid: r.uuid()?,
            kind: r.varint()?,
            pos: [r.f64()?, r.f64()?, r.f64()?],
            pitch: r.u8()?,
            yaw: r.u8()?,
            head_yaw: r.u8()?,
            data: r.varint()?,
            velocity: [r.i16()?, r.i16()?, r.i16()?],
        })
    }
}

/// Remove Entities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveEntities(pub Vec<i32>);

impl Packet for RemoveEntities {
    const ID: i32 = 0x40;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.0.len() as i32);
        for id in &self.0 {
            w.varint(*id);
        }
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let n = r.varint()?.clamp(0, 65536) as usize;
        let mut ids = Vec::with_capacity(n.min(1024));
        for _ in 0..n {
            ids.push(r.varint()?);
        }
        Ok(RemoveEntities(ids))
    }
}

/// Update Entity Position / Position and Rotation / Rotation: deltas in 1/4096 block, angles
/// in 1/256 turn. `delta` is `None` for rotation-only updates and `rotation` for position-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveEntity {
    pub id: i32,
    pub delta: Option<[i16; 3]>,
    pub rotation: Option<[u8; 2]>,
    pub on_ground: bool,
}

fn decode_move(r: &mut Reader, pos: bool, rot: bool) -> Result<MoveEntity> {
    let id = r.varint()?;
    let delta = if pos {
        Some([r.i16()?, r.i16()?, r.i16()?])
    } else {
        None
    };
    let rotation = if rot { Some([r.u8()?, r.u8()?]) } else { None };
    Ok(MoveEntity {
        id,
        delta,
        rotation,
        on_ground: r.bool()?,
    })
}

fn encode_move(m: &MoveEntity, w: &mut Writer) {
    w.varint(m.id);
    if let Some(d) = m.delta {
        w.i16(d[0]).i16(d[1]).i16(d[2]);
    }
    if let Some(a) = m.rotation {
        w.u8(a[0]).u8(a[1]);
    }
    w.bool(m.on_ground);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveEntityPos(pub MoveEntity);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveEntityPosRot(pub MoveEntity);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveEntityRot(pub MoveEntity);

impl Packet for MoveEntityPos {
    const ID: i32 = 0x2C;
    fn encode(&self, w: &mut Writer) {
        encode_move(&self.0, w);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        decode_move(r, true, false).map(MoveEntityPos)
    }
}

impl Packet for MoveEntityPosRot {
    const ID: i32 = 0x2D;
    fn encode(&self, w: &mut Writer) {
        encode_move(&self.0, w);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        decode_move(r, true, true).map(MoveEntityPosRot)
    }
}

impl Packet for MoveEntityRot {
    const ID: i32 = 0x2E;
    fn encode(&self, w: &mut Writer) {
        encode_move(&self.0, w);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        decode_move(r, false, true).map(MoveEntityRot)
    }
}

/// Teleport Entity: absolute position and rotation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TeleportEntity {
    pub id: i32,
    pub pos: [f64; 3],
    pub yaw: u8,
    pub pitch: u8,
    pub on_ground: bool,
}

impl Packet for TeleportEntity {
    const ID: i32 = 0x6D;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.id)
            .f64(self.pos[0])
            .f64(self.pos[1])
            .f64(self.pos[2])
            .u8(self.yaw)
            .u8(self.pitch)
            .bool(self.on_ground);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(TeleportEntity {
            id: r.varint()?,
            pos: [r.f64()?, r.f64()?, r.f64()?],
            yaw: r.u8()?,
            pitch: r.u8()?,
            on_ground: r.bool()?,
        })
    }
}

/// Set Head Rotation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RotateHead {
    pub id: i32,
    pub head_yaw: u8,
}

impl Packet for RotateHead {
    const ID: i32 = 0x46;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.id).u8(self.head_yaw);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(RotateHead {
            id: r.varint()?,
            head_yaw: r.u8()?,
        })
    }
}

/// An item stack as 1.20.4 sends it (empty slots are `None`).
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub item: i32,
    pub count: i8,
    pub nbt: Option<Nbt>,
}

fn read_slot(r: &mut Reader) -> Result<Option<Slot>> {
    if !r.bool()? {
        return Ok(None);
    }
    Ok(Some(Slot {
        item: r.varint()?,
        count: r.i8()?,
        nbt: nbt::read_network(r)?,
    }))
}

fn write_slot(w: &mut Writer, s: &Option<Slot>) {
    match s {
        None => {
            w.bool(false);
        }
        Some(s) => {
            w.bool(true).varint(s.item).i8(s.count);
            nbt::write_network(&mut w.buf, s.nbt.as_ref());
        }
    }
}

/// Set Container Content: every slot of a window (0 = the player's inventory).
#[derive(Debug, Clone, PartialEq)]
pub struct SetContainerContent {
    pub window: u8,
    pub state_id: i32,
    pub slots: Vec<Option<Slot>>,
    /// The stack held by the mouse cursor.
    pub carried: Option<Slot>,
}

impl Packet for SetContainerContent {
    const ID: i32 = 0x13;
    fn encode(&self, w: &mut Writer) {
        w.u8(self.window)
            .varint(self.state_id)
            .varint(self.slots.len() as i32);
        for s in &self.slots {
            write_slot(w, s);
        }
        write_slot(w, &self.carried);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let window = r.u8()?;
        let state_id = r.varint()?;
        let n = r.varint()?.clamp(0, 1024) as usize;
        let mut slots = Vec::with_capacity(n);
        for _ in 0..n {
            slots.push(read_slot(r)?);
        }
        Ok(SetContainerContent {
            window,
            state_id,
            slots,
            carried: read_slot(r)?,
        })
    }
}

/// Set Container Slot: one slot (window -1 = the cursor, -2 = the player's inventory).
#[derive(Debug, Clone, PartialEq)]
pub struct SetContainerSlot {
    pub window: i8,
    pub state_id: i32,
    pub slot: i16,
    pub item: Option<Slot>,
}

impl Packet for SetContainerSlot {
    const ID: i32 = 0x15;
    fn encode(&self, w: &mut Writer) {
        w.i8(self.window).varint(self.state_id).i16(self.slot);
        write_slot(w, &self.item);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SetContainerSlot {
            window: r.i8()?,
            state_id: r.varint()?,
            slot: r.i16()?,
            item: read_slot(r)?,
        })
    }
}

// Set Held Item (clientbound): the selected hotbar slot, 0..8.
scalar_packet!(CSetHeldItem(i8), 0x51, i8);

/// Set Entity Velocity, in 1/8000 block per tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetEntityMotion {
    pub entity_id: i32,
    pub velocity: [i16; 3],
}

impl Packet for SetEntityMotion {
    const ID: i32 = 0x58;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.entity_id)
            .i16(self.velocity[0])
            .i16(self.velocity[1])
            .i16(self.velocity[2]);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SetEntityMotion {
            entity_id: r.varint()?,
            velocity: [r.i16()?, r.i16()?, r.i16()?],
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttributeModifier {
    pub uuid: u128,
    pub amount: f64,
    /// 0 add, 1 multiply base, 2 multiply total.
    pub operation: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttributeSnapshot {
    pub key: String,
    pub base: f64,
    pub modifiers: Vec<AttributeModifier>,
}

/// Update Attributes.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateAttributes {
    pub entity_id: i32,
    pub attributes: Vec<AttributeSnapshot>,
}

impl Packet for UpdateAttributes {
    const ID: i32 = 0x71;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.entity_id)
            .varint(self.attributes.len() as i32);
        for a in &self.attributes {
            w.string(&a.key)
                .f64(a.base)
                .varint(a.modifiers.len() as i32);
            for m in &a.modifiers {
                w.uuid(m.uuid).f64(m.amount).u8(m.operation);
            }
        }
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let entity_id = r.varint()?;
        let n = r.varint()?.max(0) as usize;
        let mut attributes = Vec::with_capacity(n.min(64));
        for _ in 0..n {
            let key = r.identifier()?;
            let base = r.f64()?;
            let m = r.varint()?.max(0) as usize;
            let mut modifiers = Vec::with_capacity(m.min(64));
            for _ in 0..m {
                modifiers.push(AttributeModifier {
                    uuid: r.uuid()?,
                    amount: r.f64()?,
                    operation: r.u8()?,
                });
            }
            attributes.push(AttributeSnapshot {
                key,
                base,
                modifiers,
            });
        }
        Ok(UpdateAttributes {
            entity_id,
            attributes,
        })
    }
}

/// Synchronize Player Position. Flags mark which fields are relative.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyncPosition {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub flags: u8,
    pub teleport_id: i32,
}

impl SyncPosition {
    pub const REL_X: u8 = 0x01;
    pub const REL_Y: u8 = 0x02;
    pub const REL_Z: u8 = 0x04;
    pub const REL_YAW: u8 = 0x08;
    pub const REL_PITCH: u8 = 0x10;

    /// Resolve against the current position/rotation.
    pub fn apply(&self, pos: [f64; 3], rot: [f32; 2]) -> ([f64; 3], [f32; 2]) {
        let rel = |bit: u8, cur: f64, v: f64| if self.flags & bit != 0 { cur + v } else { v };
        let relf = |bit: u8, cur: f32, v: f32| if self.flags & bit != 0 { cur + v } else { v };
        (
            [
                rel(Self::REL_X, pos[0], self.x),
                rel(Self::REL_Y, pos[1], self.y),
                rel(Self::REL_Z, pos[2], self.z),
            ],
            [
                relf(Self::REL_YAW, rot[0], self.yaw),
                relf(Self::REL_PITCH, rot[1], self.pitch),
            ],
        )
    }
}

impl Packet for SyncPosition {
    const ID: i32 = 0x3E;
    fn encode(&self, w: &mut Writer) {
        w.f64(self.x)
            .f64(self.y)
            .f64(self.z)
            .f32(self.yaw)
            .f32(self.pitch)
            .u8(self.flags)
            .varint(self.teleport_id);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SyncPosition {
            x: r.f64()?,
            y: r.f64()?,
            z: r.f64()?,
            yaw: r.f32()?,
            pitch: r.f32()?,
            flags: r.u8()?,
            teleport_id: r.varint()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CRemoveResourcePack(pub RemoveResourcePack);

impl Packet for CRemoveResourcePack {
    const ID: i32 = 0x43;
    fn encode(&self, w: &mut Writer) {
        self.0.encode(w)
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(CRemoveResourcePack(RemoveResourcePack::decode(r)?))
    }
}

wrapper_packet!(CAddResourcePack(AddResourcePack), 0x44);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Respawn {
    pub spawn: SpawnInfo,
    /// Bit 0x01 keep attributes, 0x02 keep metadata.
    pub data_kept: u8,
}

impl Packet for Respawn {
    const ID: i32 = 0x45;
    fn encode(&self, w: &mut Writer) {
        self.spawn.encode(w);
        w.u8(self.data_kept);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(Respawn {
            spawn: SpawnInfo::decode(r)?,
            data_kept: r.u8()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetCenterChunk {
    pub x: i32,
    pub z: i32,
}

impl Packet for SetCenterChunk {
    const ID: i32 = 0x52;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.x).varint(self.z);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SetCenterChunk {
            x: r.varint()?,
            z: r.varint()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetDefaultSpawn {
    pub pos: BlockPos,
    pub angle: f32,
}

impl Packet for SetDefaultSpawn {
    const ID: i32 = 0x54;
    fn encode(&self, w: &mut Writer) {
        w.position_packed(self.pos).f32(self.angle);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SetDefaultSpawn {
            pos: r.position_packed()?,
            angle: r.f32()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetHealth {
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
}

impl Packet for SetHealth {
    const ID: i32 = 0x5B;
    fn encode(&self, w: &mut Writer) {
        w.f32(self.health).varint(self.food).f32(self.saturation);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SetHealth {
            health: r.f32()?,
            food: r.varint()?,
            saturation: r.f32()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateTime {
    pub world_age: i64,
    pub time_of_day: i64,
}

impl Packet for UpdateTime {
    const ID: i32 = 0x62;
    fn encode(&self, w: &mut Writer) {
        w.i64(self.world_age).i64(self.time_of_day);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(UpdateTime {
            world_age: r.i64()?,
            time_of_day: r.i64()?,
        })
    }
}

/// Player Chat Message (0x37). Signatures and history are skipped; we keep what is displayed.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerChat {
    pub sender: u128,
    pub message: String,
    pub unsigned_content: Option<Nbt>,
    /// 0 pass-through, 1 fully filtered, 2 partially filtered.
    pub filter: i32,
    pub chat_type: i32,
    pub sender_name: Option<Nbt>,
    pub target_name: Option<Nbt>,
}

impl Packet for PlayerChat {
    const ID: i32 = 0x37;
    fn encode(&self, w: &mut Writer) {
        w.uuid(self.sender).varint(0).bool(false);
        w.string(&self.message).i64(0).i64(0).varint(0);
        w.bool(self.unsigned_content.is_some());
        if let Some(c) = &self.unsigned_content {
            nbt::write_network(&mut w.buf, Some(c));
        }
        w.varint(self.filter);
        if self.filter == 2 {
            w.bitset(&[]);
        }
        w.varint(self.chat_type);
        nbt::write_network(&mut w.buf, self.sender_name.as_ref());
        w.bool(self.target_name.is_some());
        if let Some(t) = &self.target_name {
            nbt::write_network(&mut w.buf, Some(t));
        }
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let sender = r.uuid()?;
        let _index = r.varint()?;
        if r.bool()? {
            r.bytes(256)?;
        }
        let message = r.string(256)?;
        let _timestamp = r.i64()?;
        let _salt = r.i64()?;
        let previous = r.len("previous messages", 20)?;
        for _ in 0..previous {
            if r.varint()? == 0 {
                r.bytes(256)?;
            }
        }
        let unsigned_content = if r.bool()? {
            nbt::read_network(r)?
        } else {
            None
        };
        let filter = r.varint()?;
        if filter == 2 {
            r.bitset()?;
        }
        let chat_type = r.varint()?;
        let sender_name = nbt::read_network(r)?;
        let target_name = if r.bool()? {
            nbt::read_network(r)?
        } else {
            None
        };
        Ok(PlayerChat {
            sender,
            message,
            unsigned_content,
            filter,
            chat_type,
            sender_name,
            target_name,
        })
    }
}

/// Disguised Chat Message (0x1C): chat from the console or `/say` without a player signature.
#[derive(Debug, Clone, PartialEq)]
pub struct DisguisedChat {
    pub message: Option<Nbt>,
    pub chat_type: i32,
    pub sender_name: Option<Nbt>,
    pub target_name: Option<Nbt>,
}

impl Packet for DisguisedChat {
    const ID: i32 = 0x1C;
    fn encode(&self, w: &mut Writer) {
        nbt::write_network(&mut w.buf, self.message.as_ref());
        w.varint(self.chat_type);
        nbt::write_network(&mut w.buf, self.sender_name.as_ref());
        w.bool(self.target_name.is_some());
        if let Some(t) = &self.target_name {
            nbt::write_network(&mut w.buf, Some(t));
        }
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let message = nbt::read_network(r)?;
        let chat_type = r.varint()?;
        let sender_name = nbt::read_network(r)?;
        let target_name = if r.bool()? {
            nbt::read_network(r)?
        } else {
            None
        };
        Ok(DisguisedChat {
            message,
            chat_type,
            sender_name,
            target_name,
        })
    }
}

empty_packet!(StartConfiguration, 0x67);

#[derive(Debug, Clone, PartialEq)]
pub struct SystemChat {
    pub content: Option<Nbt>,
    /// True = action bar.
    pub overlay: bool,
}

impl Packet for SystemChat {
    const ID: i32 = 0x69;
    fn encode(&self, w: &mut Writer) {
        nbt::write_network(&mut w.buf, self.content.as_ref());
        w.bool(self.overlay);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SystemChat {
            content: nbt::read_network(r)?,
            overlay: r.bool()?,
        })
    }
}

/// Block Entity Data: a block entity's NBT (sign text, banner patterns, skull owner).
#[derive(Debug, Clone, PartialEq)]
pub struct BlockEntityData {
    pub pos: BlockPos,
    /// `minecraft:block_entity_type` registry id.
    pub kind: i32,
    pub data: Option<Nbt>,
}

impl Packet for BlockEntityData {
    const ID: i32 = 0x07;
    fn encode(&self, w: &mut Writer) {
        w.position_packed(self.pos).varint(self.kind);
        nbt::write_network(&mut w.buf, self.data.as_ref());
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(BlockEntityData {
            pos: r.position_packed()?,
            kind: r.varint()?,
            data: nbt::read_network(r)?,
        })
    }
}

/// Block Action (`ClientboundBlockEventPacket`): chest lids, shulker boxes, bells, note
/// blocks, pistons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockAction {
    pub pos: BlockPos,
    pub action: u8,
    pub param: u8,
    /// Block registry id.
    pub block: i32,
}

impl Packet for BlockAction {
    const ID: i32 = 0x08;
    fn encode(&self, w: &mut Writer) {
        w.position_packed(self.pos)
            .u8(self.action)
            .u8(self.param)
            .varint(self.block);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(BlockAction {
            pos: r.position_packed()?,
            action: r.u8()?,
            param: r.u8()?,
            block: r.varint()?,
        })
    }
}

/// An entity data value (`EntityDataSerializers`, 1.20.4 ids). Values the client doesn't use
/// yet are skipped by size; a value whose size depends on its content (particles, global
/// positions) ends the list, since nothing after it can be found.
#[derive(Debug, Clone, PartialEq)]
pub enum MetaValue {
    Byte(i8),
    Int(i32),
    Long(i64),
    Float(f32),
    String(String),
    Component(Option<Nbt>),
    Item(Option<Slot>),
    Bool(bool),
    Floats3([f32; 3]),
    Pos(BlockPos),
    OptionalPos(Option<BlockPos>),
    Direction(i32),
    OptionalUuid(Option<u128>),
    BlockState(i32),
    /// 0 when absent.
    OptionalBlockState(i32),
    Nbt(Option<Nbt>),
    VillagerData([i32; 3]),
    /// Unsigned int plus one, 0 when absent.
    OptionalInt(i32),
    Pose(i32),
    /// Cat, frog, painting and sniffer variants/states.
    Variant(i32),
    Quaternion([f32; 4]),
}

/// Set Entity Metadata: changed data values of an entity, by index.
#[derive(Debug, Clone, PartialEq)]
pub struct SetEntityMetadata {
    pub id: i32,
    pub values: Vec<(u8, MetaValue)>,
}

fn read_meta_value(r: &mut Reader, kind: i32) -> Result<Option<MetaValue>> {
    use MetaValue as M;
    Ok(Some(match kind {
        0 => M::Byte(r.i8()?),
        1 => M::Int(r.varint()?),
        2 => M::Long(r.varlong()?),
        3 => M::Float(r.f32()?),
        4 => M::String(r.string(32767)?),
        5 => M::Component(nbt::read_network(r)?),
        6 => M::Component(if r.bool()? {
            nbt::read_network(r)?
        } else {
            None
        }),
        7 => M::Item(read_slot(r)?),
        8 => M::Bool(r.bool()?),
        9 | 26 => M::Floats3([r.f32()?, r.f32()?, r.f32()?]),
        10 => M::Pos(r.position_packed()?),
        11 => M::OptionalPos(r.option(|r| r.position_packed())?),
        12 => M::Direction(r.varint()?),
        13 => M::OptionalUuid(r.option(|r| r.uuid())?),
        14 => M::BlockState(r.varint()?),
        15 => M::OptionalBlockState(r.varint()?),
        16 => M::Nbt(nbt::read_network(r)?),
        18 => M::VillagerData([r.varint()?, r.varint()?, r.varint()?]),
        19 => M::OptionalInt(r.varint()?),
        20 => M::Pose(r.varint()?),
        21 | 22 | 24 | 25 => M::Variant(r.varint()?),
        27 => M::Quaternion([r.f32()?, r.f32()?, r.f32()?, r.f32()?]),
        _ => return Ok(None),
    }))
}

fn write_meta_value(w: &mut Writer, v: &MetaValue) -> i32 {
    use MetaValue as M;
    match v {
        M::Byte(b) => {
            w.i8(*b);
            0
        }
        M::Int(i) => {
            w.varint(*i);
            1
        }
        M::Long(l) => {
            w.varlong(*l);
            2
        }
        M::Float(f) => {
            w.f32(*f);
            3
        }
        M::String(s) => {
            w.string(s);
            4
        }
        M::Component(c) => {
            nbt::write_network(&mut w.buf, c.as_ref());
            5
        }
        M::Item(s) => {
            write_slot(w, s);
            7
        }
        M::Bool(b) => {
            w.bool(*b);
            8
        }
        M::Floats3(f) => {
            w.f32(f[0]).f32(f[1]).f32(f[2]);
            9
        }
        M::Pos(p) => {
            w.position_packed(*p);
            10
        }
        M::OptionalPos(p) => {
            w.option(p.as_ref(), |w, p| {
                w.position_packed(*p);
            });
            11
        }
        M::Direction(d) => {
            w.varint(*d);
            12
        }
        M::OptionalUuid(u) => {
            w.option(u.as_ref(), |w, u| {
                w.uuid(*u);
            });
            13
        }
        M::BlockState(s) => {
            w.varint(*s);
            14
        }
        M::OptionalBlockState(s) => {
            w.varint(*s);
            15
        }
        M::Nbt(n) => {
            nbt::write_network(&mut w.buf, n.as_ref());
            16
        }
        M::VillagerData(d) => {
            w.varint(d[0]).varint(d[1]).varint(d[2]);
            18
        }
        M::OptionalInt(i) => {
            w.varint(*i);
            19
        }
        M::Pose(p) => {
            w.varint(*p);
            20
        }
        M::Variant(v) => {
            w.varint(*v);
            21
        }
        M::Quaternion(q) => {
            w.f32(q[0]).f32(q[1]).f32(q[2]).f32(q[3]);
            27
        }
    }
}

impl Packet for SetEntityMetadata {
    const ID: i32 = 0x56;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.id);
        for (index, v) in &self.values {
            w.u8(*index);
            let mut body = Writer::new();
            let kind = write_meta_value(&mut body, v);
            w.varint(kind).bytes(&body.buf);
        }
        w.u8(0xFF);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let id = r.varint()?;
        let mut values = Vec::new();
        loop {
            let index = r.u8()?;
            if index == 0xFF {
                break;
            }
            let kind = r.varint()?;
            match read_meta_value(r, kind)? {
                Some(v) => values.push((index, v)),
                None => {
                    // Unknown size: keep what came before and drop the rest.
                    r.rest();
                    break;
                }
            }
        }
        Ok(SetEntityMetadata { id, values })
    }
}

/// Spawn Experience Orb.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnExperienceOrb {
    pub id: i32,
    pub pos: [f64; 3],
    pub value: i16,
}

impl Packet for SpawnExperienceOrb {
    const ID: i32 = 0x02;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.id)
            .f64(self.pos[0])
            .f64(self.pos[1])
            .f64(self.pos[2])
            .i16(self.value);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SpawnExperienceOrb {
            id: r.varint()?,
            pos: [r.f64()?, r.f64()?, r.f64()?],
            value: r.i16()?,
        })
    }
}

packet_enum!(Clientbound {
    SpawnExperienceOrb(SpawnExperienceOrb),
    SetEntityMetadata(SetEntityMetadata),
    BlockEntityData(BlockEntityData),
    BlockAction(BlockAction),
    BundleDelimiter(BundleDelimiter),
    ChunkBatchFinished(ChunkBatchFinished),
    ChunkBatchStart(ChunkBatchStart),
    PluginMessage(CPluginMessage),
    Disconnect(Disconnect),
    UnloadChunk(UnloadChunk),
    GameEvent(GameEvent),
    KeepAlive(CKeepAlive),
    ChunkData(ChunkData),
    Login(Login),
    Ping(Ping),
    SyncPosition(SyncPosition),
    RemoveResourcePack(CRemoveResourcePack),
    AddResourcePack(CAddResourcePack),
    Respawn(Respawn),
    SetCenterChunk(SetCenterChunk),
    SetDefaultSpawn(SetDefaultSpawn),
    SetHealth(SetHealth),
    UpdateTime(UpdateTime),
    StartConfiguration(StartConfiguration),
    SystemChat(SystemChat),
    PlayerChat(PlayerChat),
    DisguisedChat(DisguisedChat),
    PlayerAbilities(CPlayerAbilities),
    SetEntityMotion(SetEntityMotion),
    UpdateAttributes(UpdateAttributes),
    BlockChangedAck(BlockChangedAck),
    SetContainerContent(SetContainerContent),
    SetContainerSlot(SetContainerSlot),
    SetHeldItem(CSetHeldItem),
    SpawnEntity(SpawnEntity),
    RemoveEntities(RemoveEntities),
    MoveEntityPos(MoveEntityPos),
    MoveEntityPosRot(MoveEntityPosRot),
    MoveEntityRot(MoveEntityRot),
    TeleportEntity(TeleportEntity),
    RotateHead(RotateHead),
});

impl Clientbound {
    /// Human-readable name for well-known play packet ids, for logging unknown packets.
    pub fn name_of(id: i32) -> &'static str {
        PLAY_CLIENTBOUND_NAMES
            .get(id as usize)
            .copied()
            .unwrap_or("?")
    }
}

/// Names of all 1.20.4 clientbound play packets, indexed by id.
pub const PLAY_CLIENTBOUND_NAMES: [&str; 0x75] = [
    "bundle_delimiter",
    "spawn_entity",
    "spawn_experience_orb",
    "entity_animation",
    "award_statistics",
    "acknowledge_block_change",
    "set_block_destroy_stage",
    "block_entity_data",
    "block_action",
    "block_update",
    "boss_bar",
    "change_difficulty",
    "chunk_batch_finished",
    "chunk_batch_start",
    "chunk_biomes",
    "clear_titles",
    "command_suggestions",
    "commands",
    "close_container",
    "set_container_content",
    "set_container_property",
    "set_container_slot",
    "set_cooldown",
    "chat_suggestions",
    "plugin_message",
    "damage_event",
    "delete_message",
    "disconnect",
    "disguised_chat",
    "entity_event",
    "explosion",
    "unload_chunk",
    "game_event",
    "open_horse_screen",
    "hurt_animation",
    "initialize_world_border",
    "keep_alive",
    "chunk_data_and_light",
    "world_event",
    "particle",
    "update_light",
    "login",
    "map_data",
    "merchant_offers",
    "update_entity_position",
    "update_entity_position_and_rotation",
    "update_entity_rotation",
    "move_vehicle",
    "open_book",
    "open_screen",
    "open_sign_editor",
    "ping",
    "ping_response",
    "place_ghost_recipe",
    "player_abilities",
    "player_chat",
    "end_combat",
    "enter_combat",
    "combat_death",
    "player_info_remove",
    "player_info_update",
    "look_at",
    "synchronize_player_position",
    "update_recipe_book",
    "remove_entities",
    "remove_entity_effect",
    "reset_score",
    "remove_resource_pack",
    "add_resource_pack",
    "respawn",
    "set_head_rotation",
    "update_section_blocks",
    "select_advancements_tab",
    "server_data",
    "set_action_bar_text",
    "set_border_center",
    "set_border_lerp_size",
    "set_border_size",
    "set_border_warning_delay",
    "set_border_warning_distance",
    "set_camera",
    "set_held_item",
    "set_center_chunk",
    "set_render_distance",
    "set_default_spawn_position",
    "display_objective",
    "set_entity_metadata",
    "link_entities",
    "set_entity_velocity",
    "set_equipment",
    "set_experience",
    "set_health",
    "update_objectives",
    "set_passengers",
    "update_teams",
    "update_score",
    "set_simulation_distance",
    "set_subtitle_text",
    "update_time",
    "set_title_text",
    "set_title_animation_times",
    "entity_sound_effect",
    "sound_effect",
    "start_configuration",
    "stop_sound",
    "system_chat",
    "set_tab_list_header_and_footer",
    "tag_query_response",
    "pickup_item",
    "teleport_entity",
    "set_ticking_state",
    "step_tick",
    "update_advancements",
    "update_attributes",
    "entity_effect",
    "update_recipes",
    "update_tags",
];

// ---- Serverbound ----

scalar_packet!(ConfirmTeleport(i32), 0x00, varint);
/// Unsigned chat command (without the leading `/`). Offline-mode servers accept these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatCommand {
    pub command: String,
    pub timestamp: i64,
    pub salt: i64,
}

impl Packet for ChatCommand {
    const ID: i32 = 0x04;
    fn encode(&self, w: &mut Writer) {
        // No argument signatures, no acknowledged messages (count 0, 20-bit fixed bitset).
        w.string(&self.command)
            .i64(self.timestamp)
            .i64(self.salt)
            .varint(0)
            .varint(0)
            .bytes(&[0, 0, 0]);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let p = ChatCommand {
            command: r.string(256)?,
            timestamp: r.i64()?,
            salt: r.i64()?,
        };
        let sigs = r.len("argument signatures", 8)?;
        for _ in 0..sigs {
            r.string(16)?;
            r.bytes(256)?;
        }
        r.varint()?;
        r.bytes(3)?;
        Ok(p)
    }
}

/// Unsigned chat message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub message: String,
    pub timestamp: i64,
    pub salt: i64,
}

impl Packet for ChatMessage {
    const ID: i32 = 0x05;
    fn encode(&self, w: &mut Writer) {
        w.string(&self.message)
            .i64(self.timestamp)
            .i64(self.salt)
            .bool(false)
            .varint(0)
            .bytes(&[0, 0, 0]);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        let p = ChatMessage {
            message: r.string(256)?,
            timestamp: r.i64()?,
            salt: r.i64()?,
        };
        if r.bool()? {
            r.bytes(256)?;
        }
        r.varint()?;
        r.bytes(3)?;
        Ok(p)
    }
}

scalar_packet!(ChunkBatchReceived(f32), 0x07, f32);
// Client Command action: 0 = perform respawn, 1 = request stats.
scalar_packet!(ClientCommand(i32), 0x08, varint);
wrapper_packet!(SClientInformation(ClientInformation), 0x09);
empty_packet!(AcknowledgeConfiguration, 0x0B);
wrapper_packet!(SPluginMessage(PluginMessage), 0x10);
scalar_packet!(SKeepAlive(i64), 0x15, i64);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetPlayerPosition {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub on_ground: bool,
}

impl Packet for SetPlayerPosition {
    const ID: i32 = 0x17;
    fn encode(&self, w: &mut Writer) {
        w.f64(self.x).f64(self.y).f64(self.z).bool(self.on_ground);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SetPlayerPosition {
            x: r.f64()?,
            y: r.f64()?,
            z: r.f64()?,
            on_ground: r.bool()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetPlayerPositionRotation {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
}

impl Packet for SetPlayerPositionRotation {
    const ID: i32 = 0x18;
    fn encode(&self, w: &mut Writer) {
        w.f64(self.x)
            .f64(self.y)
            .f64(self.z)
            .f32(self.yaw)
            .f32(self.pitch)
            .bool(self.on_ground);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SetPlayerPositionRotation {
            x: r.f64()?,
            y: r.f64()?,
            z: r.f64()?,
            yaw: r.f32()?,
            pitch: r.f32()?,
            on_ground: r.bool()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetPlayerRotation {
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
}

impl Packet for SetPlayerRotation {
    const ID: i32 = 0x19;
    fn encode(&self, w: &mut Writer) {
        w.f32(self.yaw).f32(self.pitch).bool(self.on_ground);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(SetPlayerRotation {
            yaw: r.f32()?,
            pitch: r.f32()?,
            on_ground: r.bool()?,
        })
    }
}

scalar_packet!(SetPlayerOnGround(bool), 0x1A, bool);

// Player Abilities (serverbound): only the flying bit (0x02) is read by the server.
scalar_packet!(SPlayerAbilities(u8), 0x20, u8);

/// Player Command: sneaking, sprinting, leaving a bed, horse jumps, elytra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerCommand {
    pub entity_id: i32,
    pub action: i32,
    /// Horse jump strength (0..100); 0 otherwise.
    pub data: i32,
}

impl PlayerCommand {
    pub const PRESS_SHIFT_KEY: i32 = 0;
    pub const RELEASE_SHIFT_KEY: i32 = 1;
    pub const STOP_SLEEPING: i32 = 2;
    pub const START_SPRINTING: i32 = 3;
    pub const STOP_SPRINTING: i32 = 4;
    pub const START_FALL_FLYING: i32 = 8;
}

impl Packet for PlayerCommand {
    const ID: i32 = 0x22;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.entity_id)
            .varint(self.action)
            .varint(self.data);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(PlayerCommand {
            entity_id: r.varint()?,
            action: r.varint()?,
            data: r.varint()?,
        })
    }
}

/// Player Action: digging (start 0, abort 1, finish 2), dropping items, swapping hands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerAction {
    pub status: i32,
    pub pos: BlockPos,
    /// Direction 3D data value: down, up, north, south, west, east.
    pub face: u8,
    /// Block-change sequence the server acknowledges with Acknowledge Block Change.
    pub sequence: i32,
}

impl PlayerAction {
    pub const START_DESTROY_BLOCK: i32 = 0;
    pub const ABORT_DESTROY_BLOCK: i32 = 1;
    pub const STOP_DESTROY_BLOCK: i32 = 2;
}

impl Packet for PlayerAction {
    const ID: i32 = 0x21;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.status)
            .position_packed(self.pos)
            .u8(self.face)
            .varint(self.sequence);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(PlayerAction {
            status: r.varint()?,
            pos: r.position_packed()?,
            face: r.u8()?,
            sequence: r.varint()?,
        })
    }
}

scalar_packet!(Pong(i32), 0x24, i32);
wrapper_packet!(SResourcePackResponse(ResourcePackResponse), 0x28);

// Set Held Item (serverbound): select hotbar slot 0..8.
scalar_packet!(SSetHeldItem(i16), 0x2C, i16);

// Swing Arm: 0 main hand, 1 off hand.
scalar_packet!(SwingArm(i32), 0x33, varint);

/// Use Item On: right-click on a block face (placing blocks, opening doors, ...).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UseItemOn {
    pub hand: i32,
    pub pos: BlockPos,
    pub face: i32,
    /// Hit position inside the block, 0..1 per axis.
    pub cursor: [f32; 3],
    pub inside: bool,
    pub sequence: i32,
}

impl Packet for UseItemOn {
    const ID: i32 = 0x35;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.hand)
            .position_packed(self.pos)
            .varint(self.face);
        w.f32(self.cursor[0])
            .f32(self.cursor[1])
            .f32(self.cursor[2])
            .bool(self.inside)
            .varint(self.sequence);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(UseItemOn {
            hand: r.varint()?,
            pos: r.position_packed()?,
            face: r.varint()?,
            cursor: [r.f32()?, r.f32()?, r.f32()?],
            inside: r.bool()?,
            sequence: r.varint()?,
        })
    }
}

/// Use Item: right-click with nothing targeted (eat, throw, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UseItem {
    pub hand: i32,
    pub sequence: i32,
}

impl Packet for UseItem {
    const ID: i32 = 0x36;
    fn encode(&self, w: &mut Writer) {
        w.varint(self.hand).varint(self.sequence);
    }
    fn decode(r: &mut Reader) -> Result<Self> {
        Ok(UseItem {
            hand: r.varint()?,
            sequence: r.varint()?,
        })
    }
}

packet_enum!(
    /// Used by the in-process test server.
    Serverbound {
        ConfirmTeleport(ConfirmTeleport),
        ChunkBatchReceived(ChunkBatchReceived),
        ClientCommand(ClientCommand),
        ClientInformation(SClientInformation),
        AcknowledgeConfiguration(AcknowledgeConfiguration),
        PluginMessage(SPluginMessage),
        KeepAlive(SKeepAlive),
        SetPlayerPosition(SetPlayerPosition),
        SetPlayerPositionRotation(SetPlayerPositionRotation),
        SetPlayerOnGround(SetPlayerOnGround),
        PlayerAbilities(SPlayerAbilities),
        PlayerCommand(PlayerCommand),
        PlayerAction(PlayerAction),
        SetHeldItem(SSetHeldItem),
        SwingArm(SwingArm),
        UseItemOn(UseItemOn),
        UseItem(UseItem),
        Pong(Pong),
        ResourcePackResponse(SResourcePackResponse),
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::round_trip;

    fn spawn() -> SpawnInfo {
        SpawnInfo {
            dimension_type: "minecraft:overworld".into(),
            dimension_name: "minecraft:overworld".into(),
            hashed_seed: -42,
            game_mode: 1,
            previous_game_mode: -1,
            is_debug: false,
            is_flat: true,
            death_location: Some(DeathLocation {
                dimension: "minecraft:the_nether".into(),
                pos: BlockPos { x: -5, y: 70, z: 9 },
            }),
            portal_cooldown: 0,
        }
    }

    #[test]
    fn clientbound_round_trips() {
        round_trip(BundleDelimiter);
        round_trip(ChunkBatchFinished(81));
        round_trip(ChunkBatchStart);
        round_trip(CPluginMessage(PluginMessage::brand("vanilla")));
        round_trip(Disconnect {
            reason: Some(Nbt::Compound(vec![(
                "text".into(),
                Nbt::String("bye".into()),
            )])),
        });
        round_trip(UnloadChunk { x: -3, z: 7 });
        round_trip(GameEvent {
            event: GameEvent::WAIT_FOR_CHUNKS,
            value: 0.0,
        });
        round_trip(CKeepAlive(123));
        round_trip(BlockChangedAck(12));
        round_trip(SpawnExperienceOrb {
            id: 5,
            pos: [1.5, 64.0, -3.25],
            value: 17,
        });
        round_trip(SetEntityMetadata {
            id: 42,
            values: vec![
                (0, MetaValue::Byte(0)),
                (1, MetaValue::Int(300)),
                (5, MetaValue::Bool(true)),
                (
                    8,
                    MetaValue::Item(Some(Slot {
                        item: 7,
                        count: 3,
                        nbt: None,
                    })),
                ),
                (6, MetaValue::Pose(1)),
            ],
        });
        round_trip(BlockAction {
            pos: BlockPos { x: -5, y: 70, z: 9 },
            action: 1,
            param: 1,
            block: 187,
        });
        round_trip(BlockEntityData {
            pos: BlockPos { x: 1, y: -60, z: 2 },
            kind: 7,
            data: None,
        });
        let stone = Some(Slot {
            item: 1,
            count: 64,
            nbt: None,
        });
        let named = Some(Slot {
            item: 802,
            count: 1,
            nbt: Some(Nbt::Compound(vec![("Damage".into(), Nbt::Int(3))])),
        });
        round_trip(SetContainerContent {
            window: 0,
            state_id: 4,
            slots: vec![None, stone.clone(), named.clone()],
            carried: None,
        });
        round_trip(SetContainerSlot {
            window: 0,
            state_id: 5,
            slot: 36,
            item: named,
        });
        round_trip(CSetHeldItem(3));
        round_trip(SpawnEntity {
            id: 7,
            uuid: 0x1234,
            kind: 117,
            pos: [1.5, 64.0, -3.25],
            pitch: 0,
            yaw: 64,
            head_yaw: 70,
            data: 0,
            velocity: [0, -100, 3],
        });
        round_trip(RemoveEntities(vec![7, 300000]));
        let m = MoveEntity {
            id: 7,
            delta: Some([4096, -2, 0]),
            rotation: Some([12, 250]),
            on_ground: true,
        };
        round_trip(MoveEntityPosRot(m));
        round_trip(MoveEntityPos(MoveEntity {
            rotation: None,
            ..m
        }));
        round_trip(MoveEntityRot(MoveEntity { delta: None, ..m }));
        round_trip(TeleportEntity {
            id: 7,
            pos: [0.5, 70.0, 0.5],
            yaw: 128,
            pitch: 3,
            on_ground: false,
        });
        round_trip(RotateHead {
            id: 7,
            head_yaw: 200,
        });
        round_trip(CPlayerAbilities {
            flags: CPlayerAbilities::MAY_FLY | CPlayerAbilities::FLYING,
            flying_speed: 0.05,
            walking_speed: 0.1,
        });
        round_trip(SetEntityMotion {
            entity_id: 5,
            velocity: [-120, 3360, 0],
        });
        round_trip(UpdateAttributes {
            entity_id: 5,
            attributes: vec![AttributeSnapshot {
                key: "minecraft:generic.movement_speed".into(),
                base: 0.1,
                modifiers: vec![AttributeModifier {
                    uuid: 0x662A6B8D_DA3E_4C1C_8813_96EA6097278D,
                    amount: 0.3,
                    operation: 2,
                }],
            }],
        });
        round_trip(ChunkData {
            x: 1,
            z: -1,
            data: vec![10, 0, 0],
        });
        round_trip(Login {
            entity_id: 17,
            hardcore: false,
            dimensions: vec!["minecraft:overworld".into(), "minecraft:the_end".into()],
            max_players: 20,
            view_distance: 10,
            simulation_distance: 10,
            reduced_debug_info: false,
            enable_respawn_screen: true,
            limited_crafting: false,
            spawn: spawn(),
        });
        round_trip(Ping(5));
        round_trip(SyncPosition {
            x: 1.5,
            y: 64.0,
            z: -2.5,
            yaw: 90.0,
            pitch: 0.0,
            flags: 0x18,
            teleport_id: 1,
        });
        round_trip(CRemoveResourcePack(RemoveResourcePack { uuid: None }));
        round_trip(Respawn {
            spawn: SpawnInfo {
                death_location: None,
                ..spawn()
            },
            data_kept: 3,
        });
        round_trip(SetCenterChunk { x: -1, z: 2 });
        round_trip(SetDefaultSpawn {
            pos: BlockPos { x: 0, y: 64, z: 0 },
            angle: 0.0,
        });
        round_trip(SetHealth {
            health: 20.0,
            food: 20,
            saturation: 5.0,
        });
        round_trip(UpdateTime {
            world_age: 1,
            time_of_day: -6000,
        });
        round_trip(StartConfiguration);
        round_trip(SystemChat {
            content: Some(Nbt::String("hi".into())),
            overlay: false,
        });
        round_trip(PlayerChat {
            sender: 7,
            message: "hello".into(),
            unsigned_content: None,
            filter: 0,
            chat_type: 0,
            sender_name: Some(Nbt::String("Steve".into())),
            target_name: None,
        });
        round_trip(DisguisedChat {
            message: Some(Nbt::String("from console".into())),
            chat_type: 1,
            sender_name: Some(Nbt::String("Server".into())),
            target_name: Some(Nbt::String("Alex".into())),
        });
    }

    #[test]
    fn serverbound_round_trips() {
        round_trip(ConfirmTeleport(1));
        round_trip(ChatCommand {
            command: "gamemode creative".into(),
            timestamp: 1,
            salt: 2,
        });
        round_trip(ChatMessage {
            message: "привет".into(),
            timestamp: 3,
            salt: 4,
        });
        round_trip(ChunkBatchReceived(9.5));
        round_trip(ClientCommand(0));
        round_trip(SPlayerAbilities(CPlayerAbilities::FLYING));
        round_trip(PlayerCommand {
            entity_id: 42,
            action: PlayerCommand::START_SPRINTING,
            data: 0,
        });
        round_trip(PlayerAction {
            status: PlayerAction::START_DESTROY_BLOCK,
            pos: BlockPos {
                x: -5,
                y: 64,
                z: 1000,
            },
            face: 1,
            sequence: 7,
        });
        round_trip(SwingArm(0));
        round_trip(SSetHeldItem(8));
        round_trip(UseItemOn {
            hand: 0,
            pos: BlockPos {
                x: 1,
                y: -60,
                z: -2,
            },
            face: 3,
            cursor: [0.5, 1.0, 0.25],
            inside: false,
            sequence: 8,
        });
        round_trip(UseItem {
            hand: 0,
            sequence: 9,
        });
        round_trip(SClientInformation(ClientInformation::default()));
        round_trip(AcknowledgeConfiguration);
        round_trip(SKeepAlive(-9));
        round_trip(SetPlayerPosition {
            x: 0.5,
            y: 65.0,
            z: 0.5,
            on_ground: true,
        });
        round_trip(SetPlayerPositionRotation {
            x: 0.5,
            y: 65.0,
            z: 0.5,
            yaw: 1.0,
            pitch: 2.0,
            on_ground: false,
        });
        round_trip(SetPlayerRotation {
            yaw: 90.0,
            pitch: -12.5,
            on_ground: true,
        });
        round_trip(SetPlayerOnGround(true));
        round_trip(Pong(5));
    }

    #[test]
    fn relative_teleport() {
        let p = SyncPosition {
            x: 1.0,
            y: 0.0,
            z: 5.0,
            yaw: 10.0,
            pitch: 0.0,
            flags: SyncPosition::REL_X | SyncPosition::REL_YAW,
            teleport_id: 0,
        };
        let (pos, rot) = p.apply([10.0, 70.0, 3.0], [80.0, 15.0]);
        assert_eq!(pos, [11.0, 0.0, 5.0]);
        assert_eq!(rot, [90.0, 0.0]);
    }

    #[test]
    fn names_table_matches_ids() {
        assert_eq!(Clientbound::name_of(Login::ID), "login");
        assert_eq!(
            Clientbound::name_of(SyncPosition::ID),
            "synchronize_player_position"
        );
        assert_eq!(
            Clientbound::name_of(StartConfiguration::ID),
            "start_configuration"
        );
        assert_eq!(Clientbound::name_of(SystemChat::ID), "system_chat");
        assert_eq!(Clientbound::name_of(SetHealth::ID), "set_health");
        assert_eq!(Clientbound::name_of(0x74), "update_tags");
    }
}
