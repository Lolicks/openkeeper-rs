package toniarts.openkeeper.tools.convert.map;

import com.jme3.math.Vector2f;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.EnumSet;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.component.CreatureHunger;
import toniarts.openkeeper.game.controller.CreaturesController;
import toniarts.openkeeper.game.controller.ICreaturesController.SpawnType;
import toniarts.openkeeper.game.controller.IGameTimer;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.controller.creature.CreatureController;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

/** Exercise the actual Java spawn and hunger transitions on the same inputs as the Rust test. */
class SpawnClockParityTest {
    @Test
    void hungerClockStartsAtSpawn() throws Exception {
        var trace = Path.of(System.getenv("OPENKEEPER_HATCHERY_TRACE")).resolveSibling("spawn_clock.trace");
        int cases = 0;
        boolean beforeBoundary = false;
        boolean atBoundary = false;
        for (var rawLine : Files.readAllLines(trace)) {
            var line = rawLine.strip();
            if (line.isEmpty() || line.startsWith("#")) continue;
            var fields = line.split("\\s+");
            assertEquals(5, fields.length, line);
            cases++;
            double spawn = Double.parseDouble(fields[0]);
            int fill = Integer.parseInt(fields[1]);
            double now = Double.parseDouble(fields[2]);
            int needed = Integer.parseInt(fields[4]);
            // Keep both sides of the first meal boundary for the same fractional spawn.
            if (spawn == 30.25 && fill == 2) {
                beforeBoundary |= now == 40.125 && needed == 0;
                atBoundary |= now == 40.25 && needed == 2;
            }
            for (var kind : SpawnType.values()) replay(kind, fields, kind + ": " + line);
        }
        assertEquals(7, cases, "spawn_clock.trace must contain seven scenarios");
        assertTrue(beforeBoundary && atBoundary, "missing late-spawn hunger boundary cases");
    }

    private static void replay(SpawnType kind, String[] fields, String context) {
        var level = new GameLevel();
        level.setTicksPerSec(30);
        var def = new Creature();
        def.setCreatureId((short) 1);
        def.setFlags(EnumSet.noneOf(Creature.CreatureFlag.class));
        def.setFightStyle(Creature.FightStyle.NON_FIGHTER);
        def.setMeleeAttackType(Creature.AttackType.MELEE_BLADE);
        def.setSpells(List.of());
        def.getAttributes().setHp(100);
        def.getAttributes().setHungerRate(10f);
        def.getAttributes().setHungerFill(Short.parseShort(fields[1]));

        var kwd = (IKwdFile) Proxy.newProxyInstance(IKwdFile.class.getClassLoader(),
                new Class<?>[]{IKwdFile.class}, (p, m, a) -> switch (m.getName()) {
                    case "getGameLevel" -> level;
                    case "getThings" -> List.of();
                    case "getCreature" -> def;
                    case "getImp" -> new Creature();
                    case "getCreatureStats" -> null;
                    default -> throw new AssertionError(m.getName());
                });
        // DROP lands on an ordinary tile, outside any room.
        var map = (IMapController) Proxy.newProxyInstance(IMapController.class.getClassLoader(),
                new Class<?>[]{IMapController.class}, (p, m, a) -> {
                    if (m.getName().equals("getRoomControllerByCoordinates")) return null;
                    throw new AssertionError(m.getName());
                });
        var data = new DefaultEntityData();
        double[] clock = {0};
        IGameTimer timer = () -> clock[0];
        var creatures = new CreaturesController(kwd, data, Map.of(), timer, null, map, null);
        clock[0] = Double.parseDouble(fields[0]);
        var id = creatures.spawnCreature((short) 1, (short) 3, 1, new Vector2f(2, 2), kind);
        var creature = new CreatureController(id, data, def, null, null, timer, Map.of(), creatures,
                null, map, null, null, null, null);
        clock[0] = Double.parseDouble(fields[2]);
        int needed = Integer.parseInt(fields[4]);
        assertEquals(needed > 0, creature.isHungry(), context);
        var hunger = data.getComponent(id, CreatureHunger.class);
        if (fields[3].equals("-")) {
            assertNull(hunger, context);
        } else {
            assertEquals(Double.parseDouble(fields[3]), hunger.lastEatTime, context);
            assertEquals(needed, hunger.amountNeeded, context);
            assertEquals(Double.NEGATIVE_INFINITY, hunger.lastEatAttemptTime, context);
        }
    }
}
