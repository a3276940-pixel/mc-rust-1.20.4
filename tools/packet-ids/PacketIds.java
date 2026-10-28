import java.lang.reflect.*;
import java.util.*;
import net.minecraft.network.ConnectionProtocol;
import net.minecraft.network.protocol.PacketFlow;

public class PacketIds {
    public static void main(String[] a) throws Exception {
        net.minecraft.SharedConstants.tryDetectVersion();
        net.minecraft.server.Bootstrap.bootStrap();
        for (ConnectionProtocol p : ConnectionProtocol.values()) {
            Field flows = ConnectionProtocol.class.getDeclaredField("flows");
            flows.setAccessible(true);
            Map<?, ?> m = (Map<?, ?>) flows.get(p);
            for (Map.Entry<?, ?> e : m.entrySet()) {
                Object codec = e.getValue();
                Object set = null;
                for (Field f : codec.getClass().getDeclaredFields()) {
                    f.setAccessible(true);
                    Object v = f.get(codec);
                    if (v != null && v.getClass().getName().contains("PacketSet")) set = v;
                }
                if (set == null) { System.out.println("?? " + codec.getClass()); continue; }
                Field c2i = set.getClass().getDeclaredField("classToId");
                c2i.setAccessible(true);
                Map<?, ?> ids = (Map<?, ?>) c2i.get(set);
                TreeMap<Integer, String> sorted = new TreeMap<>();
                for (Map.Entry<?, ?> x : ids.entrySet()) sorted.put((Integer) x.getValue(), ((Class<?>) x.getKey()).getSimpleName());
                for (Map.Entry<Integer, String> x : sorted.entrySet())
                    System.out.printf("%s %s 0x%02X %s%n", p.id(), e.getKey(), x.getKey(), x.getValue());
            }
        }
    }
}
