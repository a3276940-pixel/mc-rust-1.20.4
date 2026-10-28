// Dumps the baked geometry of vanilla's entity model layers (LayerDefinitions.createRoots) from a
// Mojang-named 1.20.4 game jar into crates/mesh/src/entity_models.bin. Development tool only:
// the output is numbers (part pivots, rotations, polygons with UVs); no game code ships.
// Built and run like ExtractPhysics (see README.md); takes the output path and layer names to keep
// ("minecraft:zombie#main" ...), or keeps all layers when none are given.
//
// Format (big-endian, read by crates/mesh/src/entity.rs):
//   "MCEM" u32 version=1, u32 layers; per layer: str name, part
//   part: str name, f32 x y z xRot yRot zRot, u16 polygons, per polygon 4 x (f32 x y z u v)
//         then f32 normal x y z, u16 children, children...
//   str: u16 length, UTF-8 bytes

import java.io.*;
import java.lang.reflect.*;
import java.util.*;

import net.minecraft.SharedConstants;
import net.minecraft.client.model.geom.LayerDefinitions;
import net.minecraft.client.model.geom.ModelLayerLocation;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.model.geom.builders.LayerDefinition;
import net.minecraft.server.Bootstrap;

public class ExtractModels {
    static Field cubesF, childrenF, polygonsF, verticesF, normalF, posF, uF, vF;

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        cubesF = ModelPart.class.getDeclaredField("cubes");
        childrenF = ModelPart.class.getDeclaredField("children");
        Class<?> cube = Class.forName("net.minecraft.client.model.geom.ModelPart$Cube");
        Class<?> poly = Class.forName("net.minecraft.client.model.geom.ModelPart$Polygon");
        Class<?> vert = Class.forName("net.minecraft.client.model.geom.ModelPart$Vertex");
        polygonsF = cube.getDeclaredField("polygons");
        verticesF = poly.getDeclaredField("vertices");
        normalF = poly.getDeclaredField("normal");
        posF = vert.getDeclaredField("pos");
        uF = vert.getDeclaredField("u");
        vF = vert.getDeclaredField("v");
        for (Field f : new Field[]{cubesF, childrenF, polygonsF, verticesF, normalF, posF, uF, vF}) f.setAccessible(true);

        Set<String> keep = new HashSet<>(Arrays.asList(args).subList(1, args.length));
        Map<ModelLayerLocation, LayerDefinition> roots = LayerDefinitions.createRoots();
        TreeMap<String, LayerDefinition> sorted = new TreeMap<>();
        for (Map.Entry<ModelLayerLocation, LayerDefinition> e : roots.entrySet()) {
            String name = e.getKey().getModel() + "#" + e.getKey().getLayer();
            if (keep.isEmpty() || keep.contains(name)) sorted.put(name, e.getValue());
        }
        try (DataOutputStream o = new DataOutputStream(new BufferedOutputStream(new FileOutputStream(args[0])))) {
            o.writeBytes("MCEM");
            o.writeInt(1);
            o.writeInt(sorted.size());
            for (Map.Entry<String, LayerDefinition> e : sorted.entrySet()) {
                str(o, e.getKey());
                part(o, "root", e.getValue().bakeRoot());
            }
        }
        System.out.printf("%d of %d layers -> %s%n", sorted.size(), roots.size(), args[0]);
        if (!keep.isEmpty() && sorted.size() != keep.size()) {
            Set<String> missing = new TreeSet<>(keep);
            missing.removeAll(sorted.keySet());
            System.out.println("missing: " + missing);
        }
    }

    static void str(DataOutputStream o, String s) throws IOException {
        byte[] b = s.getBytes("UTF-8");
        o.writeShort(b.length);
        o.write(b);
    }

    @SuppressWarnings("unchecked")
    static void part(DataOutputStream o, String name, ModelPart p) throws Exception {
        str(o, name);
        for (float f : new float[]{p.x, p.y, p.z, p.xRot, p.yRot, p.zRot}) o.writeFloat(f);
        List<Object> polys = new ArrayList<>();
        for (Object c : (List<Object>) cubesF.get(p)) polys.addAll(Arrays.asList((Object[]) polygonsF.get(c)));
        o.writeShort(polys.size());
        for (Object poly : polys) {
            for (Object v : (Object[]) verticesF.get(poly)) {
                org.joml.Vector3f pos = (org.joml.Vector3f) posF.get(v);
                o.writeFloat(pos.x()); o.writeFloat(pos.y()); o.writeFloat(pos.z());
                o.writeFloat(uF.getFloat(v)); o.writeFloat(vF.getFloat(v));
            }
            org.joml.Vector3f n = (org.joml.Vector3f) normalF.get(poly);
            o.writeFloat(n.x()); o.writeFloat(n.y()); o.writeFloat(n.z());
        }
        Map<String, ModelPart> children = (Map<String, ModelPart>) childrenF.get(p);
        o.writeShort(children.size());
        for (Map.Entry<String, ModelPart> c : children.entrySet()) part(o, c.getKey(), c.getValue());
    }
}
