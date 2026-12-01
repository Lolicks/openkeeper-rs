package toniarts.openkeeper.tools.convert.map;

import com.badlogic.gdx.math.Vector2;
import com.jme3.math.Vector3f;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.Locale;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.component.CreatureComponent;
import toniarts.openkeeper.game.component.Health;
import toniarts.openkeeper.game.component.Mobile;
import toniarts.openkeeper.game.component.Navigation;
import toniarts.openkeeper.game.component.Position;
import toniarts.openkeeper.game.logic.MovementSystem;
import toniarts.openkeeper.game.map.IMapInformation;
import toniarts.openkeeper.utils.Point;

import static org.junit.jupiter.api.Assertions.assertEquals;

/** Engine-independent inputs; the reference ticks the actual MovementSystem and libGDX. */
class MovementParityTest {
    @Test
    void matchesMovementTrace() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_MOVEMENT_TRACE")))) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var f = line.split("\\|");
            var actual = sample(f);
            String expected = f[10];
            if (!String.join(";", actual).equals(expected)) {
                differences.add(f[0] + " | " + String.join(";", actual));
            }
        }
        assertEquals(List.of(), differences, "Movement trace mismatches (Java samples)");
    }

    private static List<String> sample(String[] f) {
        var data = new DefaultEntityData();
        var id = data.createEntity();
        var pose = f[5].split(",");
        var goal = point(f[6]);
        var face = point(f[7]);
        var path = new ArrayList<Vector2>();
        if (!f[8].equals("-")) {
            for (var pair : f[8].split(";")) {
                var values = pair.split(",");
                path.add(new Vector2(Float.parseFloat(values[0]), Float.parseFloat(values[1])));
            }
        }
        var creature = new CreatureComponent();
        creature.worker = f[3].equals("worker");
        data.setComponents(id, creature, new Mobile(f[3].equals("flyer"), true, true, Float.parseFloat(f[1])),
                new Position(Float.parseFloat(pose[2]), new Vector3f(Float.parseFloat(pose[0]), 1, Float.parseFloat(pose[1]))),
                new Navigation(goal, face, path));
        if (!f[2].equals("-")) {
            var health = f[2].split(",");
            data.setComponent(id, new Health(Integer.parseInt(health[0]), Integer.parseInt(health[1])));
        }
        var movement = new MovementSystem(data, map(f[4]));
        var ticks = Arrays.stream(f[9].split(",")).map(Integer::valueOf).toList();
        var samples = new ArrayList<String>();
        int stopped = 0;
        for (int tick = 1; tick <= Collections.max(ticks); tick++) {
            movement.processTick(1 / 60f);
            if (stopped == 0 && data.getComponent(id, Navigation.class) == null) stopped = tick;
            if (ticks.contains(tick)) {
                var p = data.getComponent(id, Position.class);
                samples.add(String.format(Locale.ROOT, "%.6f,%.6f,%.6f,%d", p.position.x, p.position.z, p.rotation, stopped));
            }
        }
        movement.stop();
        return samples;
    }

    private static Point point(String text) {
        if (text.equals("-")) return null;
        var parts = text.split(",");
        return new Point(Integer.parseInt(parts[0]), Integer.parseInt(parts[1]));
    }

    private static IMapInformation map(String ground) {
        return (IMapInformation) Proxy.newProxyInstance(IMapInformation.class.getClassLoader(), new Class<?>[]{IMapInformation.class},
                (proxy, method, args) -> {
                    Point p = (Point) args[0];
                    return switch (method.getName()) {
                        case "isWater" -> ground.equals("water") || ground.equals("bands") && p.x >= 3 && p.x < 6;
                        case "isLava" -> ground.equals("lava") || ground.equals("bands") && p.x >= 6 && p.x < 9;
                        default -> throw new AssertionError(method.getName());
                    };
                });
    }
}
