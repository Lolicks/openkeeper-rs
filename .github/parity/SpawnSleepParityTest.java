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
import toniarts.openkeeper.game.component.CreatureSleep;
import toniarts.openkeeper.game.controller.CreaturesController;
import toniarts.openkeeper.game.controller.ICreaturesController.SpawnType;
import toniarts.openkeeper.game.controller.IGameTimer;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.logic.CreatureSleepSystem;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

/** Run the real spawn and the first sleep update, without an intervening AI or physics tick. */
class SpawnSleepParityTest {
    @Test
    void sleepClockStartsAtSpawn() throws Exception {
        var trace = Path.of(System.getenv("OPENKEEPER_LAIR_TRACE")).resolveSibling("spawn_sleep.trace");
        int cases = 0;
        boolean beforeBoundary = false;
        boolean atBoundary = false;
        for (var rawLine : Files.readAllLines(trace)) {
            var line = rawLine.strip();
            if (line.isEmpty() || line.startsWith("#")) continue;
            var fields = line.split("\\s+");
            assertEquals(6, fields.length, line);
            cases++;
            double spawn = Double.parseDouble(fields[0]);
            int awake = Integer.parseInt(fields[1]);
            int duration = Integer.parseInt(fields[2]);
            double now = Double.parseDouble(fields[3]);
            int debt = Integer.parseInt(fields[5]);
            if (spawn == 30.25 && awake == 10 && duration == 2) {
                beforeBoundary |= now == 40.125 && debt == 0;
                atBoundary |= now == 40.25 && debt == 60;
            }
            for (var kind : SpawnType.values()) replay(kind, fields, kind + ": " + line);
        }
        assertEquals(8, cases, "spawn_sleep.trace must contain eight scenarios");
        assertTrue(beforeBoundary && atBoundary, "missing late-spawn fatigue boundary cases");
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
        def.getAttributes().setTimeAwake(Integer.parseInt(fields[1]));
        def.getAttributes().setTimeSleep(Integer.parseInt(fields[2]));
        var type = Variable.MiscVariable.MiscType.CANNOT_SLEEP_MODIFY_CREATURE_HEALTH_PER_SECOND;
        var penalty = new Variable.MiscVariable();
        penalty.setVariableId(type);
        penalty.setValue(0);
        var kwd = (IKwdFile) Proxy.newProxyInstance(IKwdFile.class.getClassLoader(),
                new Class<?>[]{IKwdFile.class}, (p, m, a) -> switch (m.getName()) {
                    case "getGameLevel" -> level;
                    case "getThings" -> List.of();
                    case "getCreature" -> def;
                    case "getImp" -> new Creature();
                    case "getCreatureStats" -> null;
                    case "getVariables" -> Map.of(type, penalty);
                    default -> throw new AssertionError(m.getName());
                });
        var map = (IMapController) Proxy.newProxyInstance(IMapController.class.getClassLoader(),
                new Class<?>[]{IMapController.class}, (p, m, a) -> {
                    if (m.getName().equals("getRoomControllerByCoordinates")) return null;
                    throw new AssertionError(m.getName());
                });
        var data = new DefaultEntityData();
        double[] clock = {0};
        IGameTimer timer = () -> clock[0];
        var creatures = new CreaturesController(kwd, data, Map.of(), timer, null, map, null);
        var system = new CreatureSleepSystem(data, kwd, timer);
        double spawn = Double.parseDouble(fields[0]);
        clock[0] = spawn;
        var id = creatures.spawnCreature((short) 1, (short) 3, 1, new Vector2f(2, 2), kind);
        clock[0] = Double.parseDouble(fields[3]);
        system.processTick(1f / level.getTicksPerSec());
        var sleep = data.getComponent(id, CreatureSleep.class);
        if (fields[4].equals("-")) {
            assertNull(sleep, context);
        } else {
            assertNotNull(sleep, context);
            boolean falling = kind == SpawnType.CONJURE;
            assertEquals(falling ? 0 : Integer.parseInt(fields[5]), sleep.sleepNeed, context);
            assertEquals(falling ? spawn : Double.parseDouble(fields[4]), sleep.lastSleepTime, context);
            assertEquals(0, sleep.sleepStartTime, context);
            assertEquals(Double.NEGATIVE_INFINITY, sleep.lastSleepAttemptTime, context);
            assertNull(sleep.lairObjectId, context);
        }
    }
}
