// Dumps per-state collision and outline shapes plus per-block movement constants from a
// Mojang-named 1.20.4 game jar into crates/world/src/physics.bin. Development tool only: the
// output is a table of numbers (game facts, like blocks_generated.rs); no game code ships.
//
//   javac -cp "<named jar>;<server libraries>" -d out ExtractPhysics.java
//   java  -cp "out;<named jar>;<server libraries>" ExtractPhysics crates/world/src/physics.bin
//
// See tools/extract-physics/README.md for where the jars come from.
//
// Format (big-endian, read by crates/world/src/physics.rs):
//   "MCPH" u32 version=2
//   u32 shapes; per shape:
//     3 x (u8 n, n+1 x f64 coords)       voxel grid boundaries per axis (x, y, z)
//     ceil(nx*ny*nz/8) bytes             fullness bits, index (x*ny + y)*nz + z, LSB first
//     u8 boxes, boxes x 6 f64            VoxelShape.toAabbs() in vanilla order
//   u32 states; per state:
//     u16 collision shape, u16 outline shape, u8 flags, u8 fluid, u8 light emission,
//     u8 sturdy faces (bit = Direction 3D data value: down, up, north, south, west, east),
//     u16 render record
//   u32 blocks; per block:
//     f32 friction, speed factor, jump factor, destroy time, explosion resistance,
//     u8 offset type (0 none, 1 XZ, 2 XYZ), f32 max horizontal offset, f32 max vertical offset
//   u32 render records; per record (distinct combinations, shared by many states):
//     u8 light block (getLightBlock), u8 render flags, u8 skip-rendering rule,
//     f32 shade brightness (getShadeBrightness), 6 x u16 face occlusion mask (per direction)
//   u32 face masks; per mask 32 bytes: 16x16 bits, bit (c * 16 + b) for the cell whose centre
//     lies in getFaceOcclusionShape, b and c being the face's other axes in x, y, z order

import java.io.*;
import java.lang.reflect.*;
import java.util.*;

import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.DoorBlock;
import net.minecraft.world.level.block.DoublePlantBlock;
import net.minecraft.world.level.block.HalfTransparentBlock;
import net.minecraft.world.level.block.IronBarsBlock;
import net.minecraft.world.level.block.MangroveRootsBlock;
import net.minecraft.world.level.block.PowderSnowBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.material.FlowingFluid;
import net.minecraft.world.level.material.FluidState;
import net.minecraft.world.level.material.Fluids;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.CollisionContext;
import net.minecraft.world.phys.shapes.DiscreteVoxelShape;
import net.minecraft.world.phys.shapes.VoxelShape;

public class ExtractPhysics {
    // State flags.
    static final int REPLACEABLE = 1, REQUIRES_TOOL = 2, LARGE_COLLISION = 4, AIR = 8, BLOCKS_MOTION = 16,
            OFFSET_COLLISION = 32, OFFSET_OUTLINE = 64, SUFFOCATING = 128;
    // Render flags.
    static final int VIEW_BLOCKING = 1, SOLID_RENDER = 2, COLLISION_FULL = 4, EMISSIVE = 8, CAN_OCCLUDE = 16,
            SEED_LOWER_HALF = 32, LEGACY_SOLID = 64;
    // Skip-rendering rules (Block.skipRendering overrides): same block, panes, mangrove roots (vertical).
    static final int SKIP_NONE = 0, SKIP_SAME = 1, SKIP_PANE = 2, SKIP_SAME_VERTICAL = 3;

    static Field shapeField;
    static Method getCoord;

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        shapeField = VoxelShape.class.getDeclaredField("shape");
        shapeField.setAccessible(true);
        getCoord = VoxelShape.class.getDeclaredMethod("get", Direction.Axis.class, int.class);
        getCoord.setAccessible(true);

        Map<String, Integer> shapeIds = new HashMap<>();
        Map<String, Integer> maskIds = new HashMap<>();
        List<byte[]> masks = new ArrayList<>();
        Map<String, Integer> recordIds = new HashMap<>();
        List<byte[]> records = new ArrayList<>();
        List<byte[]> shapes = new ArrayList<>();
        ByteArrayOutputStream statesBytes = new ByteArrayOutputStream();
        DataOutputStream st = new DataOutputStream(statesBytes);
        BlockPos zero = BlockPos.ZERO, other = new BlockPos(7, 0, 3);
        int states = Block.BLOCK_STATE_REGISTRY.size();
        int offsetStates = 0;
        for (int id = 0; id < states; id++) {
            BlockState s = Block.stateById(id);
            VoxelShape col = s.getCollisionShape(EmptyBlockGetter.INSTANCE, zero, CollisionContext.empty());
            VoxelShape out = s.getShape(EmptyBlockGetter.INSTANCE, zero, CollisionContext.empty());
            int flags = 0;
            if (s.hasOffsetFunction()) {
                // Store shapes without the position-dependent offset; the client re-applies it.
                Vec3 off = s.getOffset(EmptyBlockGetter.INSTANCE, zero);
                VoxelShape col2 = s.getCollisionShape(EmptyBlockGetter.INSTANCE, other, CollisionContext.empty());
                VoxelShape out2 = s.getShape(EmptyBlockGetter.INSTANCE, other, CollisionContext.empty());
                if (!col.isEmpty() && !col.toAabbs().equals(col2.toAabbs())) {
                    col = col.move(-off.x, -off.y, -off.z);
                    flags |= OFFSET_COLLISION;
                }
                if (!out.isEmpty() && !out.toAabbs().equals(out2.toAabbs())) {
                    out = out.move(-off.x, -off.y, -off.z);
                    flags |= OFFSET_OUTLINE;
                }
                offsetStates++;
            }
            if (s.canBeReplaced()) flags |= REPLACEABLE;
            if (s.requiresCorrectToolForDrops()) flags |= REQUIRES_TOOL;
            if (s.hasLargeCollisionShape()) flags |= LARGE_COLLISION;
            if (s.isAir()) flags |= AIR;
            if (s.blocksMotion()) flags |= BLOCKS_MOTION;
            if (s.isSuffocating(EmptyBlockGetter.INSTANCE, zero)) flags |= SUFFOCATING;
            int sturdy = 0;
            for (Direction d : Direction.values())
                if (s.isFaceSturdy(EmptyBlockGetter.INSTANCE, zero, d)) sturdy |= 1 << d.get3DDataValue();
            st.writeShort(intern(col, shapeIds, shapes));
            st.writeShort(intern(out, shapeIds, shapes));
            st.writeByte(flags);
            st.writeByte(fluid(s.getFluidState()));
            st.writeByte(s.getLightEmission());
            st.writeByte(sturdy);
            EmptyBlockGetter e = EmptyBlockGetter.INSTANCE;
            ByteArrayOutputStream recBytes = new ByteArrayOutputStream();
            DataOutputStream rec = new DataOutputStream(recBytes);
            rec.writeByte(s.getLightBlock(e, zero));
            int render = 0;
            if (s.isViewBlocking(e, zero)) render |= VIEW_BLOCKING;
            if (s.isSolidRender(e, zero)) render |= SOLID_RENDER;
            if (s.isCollisionShapeFullBlock(e, zero)) render |= COLLISION_FULL;
            if (s.emissiveRendering(e, zero)) render |= EMISSIVE;
            if (s.canOcclude()) render |= CAN_OCCLUDE;
            // getSeed overrides: two-block plants and doors seed both halves from the lower one.
            if (s.getBlock() instanceof DoublePlantBlock || s.getBlock() instanceof DoorBlock) render |= SEED_LOWER_HALF;
            if (s.isSolid()) render |= LEGACY_SOLID;
            rec.writeByte(render);
            Block b = s.getBlock();
            int skip = b instanceof HalfTransparentBlock || b instanceof PowderSnowBlock ? SKIP_SAME
                    : b instanceof IronBarsBlock ? SKIP_PANE : b instanceof MangroveRootsBlock ? SKIP_SAME_VERTICAL : SKIP_NONE;
            rec.writeByte(skip);
            rec.writeFloat(s.getShadeBrightness(e, zero));
            for (Direction d : Direction.values()) rec.writeShort(internMask(faceMask(s.getFaceOcclusionShape(e, zero, d), d), maskIds, masks));
            st.writeShort(internMask(recBytes.toByteArray(), recordIds, records));
        }

        ByteArrayOutputStream blocksBytes = new ByteArrayOutputStream();
        DataOutputStream bl = new DataOutputStream(blocksBytes);
        int blocks = BuiltInRegistries.BLOCK.size();
        for (int i = 0; i < blocks; i++) {
            Block b = BuiltInRegistries.BLOCK.byId(i);
            BlockState d = b.defaultBlockState();
            bl.writeFloat(b.getFriction());
            bl.writeFloat(b.getSpeedFactor());
            bl.writeFloat(b.getJumpFactor());
            bl.writeFloat(b.defaultDestroyTime());
            bl.writeFloat(b.getExplosionResistance());
            int type = 0;
            if (d.hasOffsetFunction()) {
                type = 1;
                for (int x = 0; x < 16 && type == 1; x++)
                    for (int z = 0; z < 16; z++)
                        if (d.getOffset(EmptyBlockGetter.INSTANCE, new BlockPos(x, 0, z)).y != 0.0) { type = 2; break; }
            }
            bl.writeByte(type);
            bl.writeFloat(b.getMaxHorizontalOffset());
            bl.writeFloat(b.getMaxVerticalOffset());
        }

        try (DataOutputStream o = new DataOutputStream(new BufferedOutputStream(new FileOutputStream(args[0])))) {
            o.writeBytes("MCPH");
            o.writeInt(2);
            o.writeInt(shapes.size());
            for (byte[] s : shapes) o.write(s);
            o.writeInt(states);
            o.write(statesBytes.toByteArray());
            o.writeInt(blocks);
            o.write(blocksBytes.toByteArray());
            o.writeInt(records.size());
            for (byte[] r : records) o.write(r);
            o.writeInt(masks.size());
            for (byte[] m : masks) o.write(m);
        }
        System.out.printf("%d states, %d blocks, %d distinct shapes, %d offset states, %d render records, %d face masks -> %s%n", states, blocks, shapes.size(), offsetStates, records.size(), masks.size(), args[0]);
    }

    /// bits 0-3 amount (0 = no fluid), bits 4-5 type (1 water, 2 lava), bit 6 falling, bit 7 source.
    static int fluid(FluidState f) {
        if (f.isEmpty()) return 0;
        int type = f.getType().isSame(Fluids.WATER) ? 1 : f.getType().isSame(Fluids.LAVA) ? 2 : 3;
        int v = f.getAmount() | type << 4;
        if (f.hasProperty(FlowingFluid.FALLING) && f.getValue(FlowingFluid.FALLING)) v |= 64;
        if (f.isSource()) v |= 128;
        return v;
    }

    /// Rasterise a face occlusion shape onto the 16x16 grid of the face (cell centres).
    static byte[] faceMask(VoxelShape s, Direction d) {
        int a = d.getAxis().ordinal();
        int ba = a == 0 ? 1 : 0, ca = a == 2 ? 1 : 2;
        byte[] m = new byte[32];
        for (AABB box : s.toAabbs()) {
            double[] lo = {box.minX, box.minY, box.minZ}, hi = {box.maxX, box.maxY, box.maxZ};
            for (int c = 0; c < 16; c++)
                for (int bb = 0; bb < 16; bb++) {
                    double u = (bb + 0.5) / 16, v = (c + 0.5) / 16;
                    if (u > lo[ba] && u < hi[ba] && v > lo[ca] && v < hi[ca]) m[(c * 16 + bb) >> 3] |= (byte) (1 << ((c * 16 + bb) & 7));
                }
        }
        return m;
    }

    static int internMask(byte[] m, Map<String, Integer> ids, List<byte[]> masks) {
        String key = Base64.getEncoder().encodeToString(m);
        Integer id = ids.get(key);
        if (id == null) {
            id = masks.size();
            ids.put(key, id);
            masks.add(m);
        }
        return id;
    }

    static int intern(VoxelShape s, Map<String, Integer> ids, List<byte[]> shapes) throws Exception {
        byte[] enc = encode(s);
        String key = Base64.getEncoder().encodeToString(enc);
        Integer id = ids.get(key);
        if (id == null) {
            id = shapes.size();
            if (id > 0xFFFF) throw new IllegalStateException("too many shapes");
            ids.put(key, id);
            shapes.add(enc);
        }
        return id;
    }

    static byte[] encode(VoxelShape s) throws Exception {
        ByteArrayOutputStream b = new ByteArrayOutputStream();
        DataOutputStream o = new DataOutputStream(b);
        DiscreteVoxelShape d = (DiscreteVoxelShape) shapeField.get(s);
        Direction.Axis[] axes = {Direction.Axis.X, Direction.Axis.Y, Direction.Axis.Z};
        int[] n = new int[3];
        for (int a = 0; a < 3; a++) {
            n[a] = d.getSize(axes[a]);
            if (n[a] > 255) throw new IllegalStateException("grid too fine");
            o.writeByte(n[a]);
            for (int i = 0; i <= n[a]; i++) o.writeDouble((double) getCoord.invoke(s, axes[a], i));
        }
        byte[] bits = new byte[(n[0] * n[1] * n[2] + 7) / 8];
        for (int x = 0; x < n[0]; x++)
            for (int y = 0; y < n[1]; y++)
                for (int z = 0; z < n[2]; z++)
                    if (d.isFull(x, y, z)) {
                        int i = (x * n[1] + y) * n[2] + z;
                        bits[i >> 3] |= (byte) (1 << (i & 7));
                    }
        o.write(bits);
        List<AABB> boxes = s.toAabbs();
        if (boxes.size() > 255) throw new IllegalStateException("too many boxes");
        o.writeByte(boxes.size());
        for (AABB a : boxes) {
            o.writeDouble(a.minX); o.writeDouble(a.minY); o.writeDouble(a.minZ);
            o.writeDouble(a.maxX); o.writeDouble(a.maxY); o.writeDouble(a.maxZ);
        }
        return b.toByteArray();
    }
}
