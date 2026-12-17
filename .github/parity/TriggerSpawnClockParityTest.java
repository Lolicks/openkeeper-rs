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
import toniarts.openkeeper.game.component.CreatureHunger;
import toniarts.openkeeper.game.controller.CreaturesController;
import toniarts.openkeeper.game.controller.ICreaturesController.SpawnType;
import toniarts.openkeeper.game.controller.GameTimeController;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.logic.GameLogicManager;
import toniarts.openkeeper.game.logic.IGameLogicUpdatable;
import toniarts.openkeeper.game.trigger.TriggerControl;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.logic.CreatureSleepSystem;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;

/** Controlled subset of GameLoopManager: sleep, level trigger, shared timer. */
class TriggerSpawnClockParityTest {
    @Test
    void scriptedSpawnUsesPreControllerTime() throws Exception {
        var trace = Path.of(System.getenv("OPENKEEPER_LAIR_TRACE")).resolveSibling("trigger_spawn_clock.trace");
        int rows = 0;
        for (String line : Files.readAllLines(trace)) {
            if (line.isBlank() || line.strip().startsWith("#")) continue;
            String[] f = line.strip().split("\\s+");
            assertEquals(4, f.length);
            run(f, line);
            rows++;
        }
        assertEquals(6, rows);
    }

    private static Map<Integer, Trigger> triggers(IKwdFile kwd) {
        var start = new TriggerGeneric(kwd);
        start.setId(1);
        start.setIdChild(2);
        start.setRepeatTimes((short) 1);
        start.setType(TriggerGeneric.TargetType.LEVEL_TIME);
        start.setTargetValueComparison(TriggerGeneric.ComparisonType.EQUAL_TO);
        start.setUserData("value", 0);
        var spawn = new TriggerAction(kwd);
        spawn.setId(2);
        spawn.setType(TriggerAction.ActionType.CREATE_CREATURE);
        spawn.setUserData("creatureId", (short) 1);
        spawn.setUserData("playerId", (short) 3);
        spawn.setUserData("level", (short) 1);
        spawn.setUserData("flag", (short) 0);
        spawn.setUserData("posX", 0);
        spawn.setUserData("posY", 0);
        return Map.of(1, start, 2, spawn);
    }

    private static void run(String[] f, String line) {
        int hz = Integer.parseInt(f[0]);
        String mode = f[1];
        int spawnTick = Integer.parseInt(f[2]);
        float dt = 1f / hz;
        var level = new GameLevel();
        level.setTicksPerSec(hz);
        var def = new Creature();
        def.setCreatureId((short) 1);
        def.setFlags(EnumSet.noneOf(Creature.CreatureFlag.class));
        def.setFightStyle(Creature.FightStyle.NON_FIGHTER);
        def.setMeleeAttackType(Creature.AttackType.MELEE_BLADE);
        def.setSpells(List.of());
        def.getAttributes().setHp(100);
        def.getAttributes().setTimeAwake(10);
        def.getAttributes().setHungerRate(10f);
        def.getAttributes().setHungerFill((short) 2);
        def.getAttributes().setTimeSleep(2);
        var type = Variable.MiscVariable.MiscType.CANNOT_SLEEP_MODIFY_CREATURE_HEALTH_PER_SECOND;
        var penalty = new Variable.MiscVariable();
        penalty.setVariableId(type);
        penalty.setValue(0);
        var kwd = (IKwdFile) Proxy.newProxyInstance(IKwdFile.class.getClassLoader(),
                new Class<?>[]{IKwdFile.class}, (p, m, a) -> switch (m.getName()) {
                    case "getGameLevel" -> level;
                    case "getThings" -> List.of();
                    case "getTriggers" -> triggers((IKwdFile) p);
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
        var timer = new GameTimeController();
        var creatures = new CreaturesController(kwd, data, Map.of(), timer, null, map, null);
        var sleep = new CreatureSleepSystem(data, kwd, timer);
        var info = (ILevelInfo) Proxy.newProxyInstance(ILevelInfo.class.getClassLoader(),
                new Class<?>[]{ILevelInfo.class}, (p, m, a) -> {
                    if (m.getName().equals("getLevelData")) return kwd;
                    throw new AssertionError(m.getName());
                });
        var trigger = mode.equals("trigger") ? new TriggerControl(null, info, timer, map, creatures, 1) : null;
        // The real trigger is called before GameTimeController by GameController.processTick.
        var triggerSlot = new IGameLogicUpdatable() {
            public void start() {}
            public void stop() {}
            public void processTick(float tpf) {
                if (trigger != null) trigger.update(tpf);
            }
        };
        var manager = new GameLogicManager(sleep, triggerSlot, timer);
        var entities = data.getEntities(CreatureSleep.class);
        manager.start();
        try {
            for (int tick = 0; tick <= 4; tick++) {
                if (tick != 0) manager.processTick(dt);
                if (tick == spawnTick && trigger == null) {
                    creatures.spawnCreature((short) 1, (short) 3, 1, new Vector2f(0, 0), SpawnType.PLACE);
                }
                String context = line + " tick " + tick;
                assertEquals(tick * (double) dt, timer.getGameTime(), context);
                entities.applyChanges();
                assertEquals(tick < spawnTick ? 0 : 1, entities.size(), context);
                if (tick < spawnTick) continue;
                var entity = entities.iterator().next();
                var current = entity.get(CreatureSleep.class);
                var hunger = data.getComponent(entity.getId(), CreatureHunger.class);
                assertNotNull(current, context);
                assertNotNull(hunger, context);
                double stamp = Integer.parseInt(f[3]) * (double) dt;
                assertEquals(stamp, current.lastSleepTime, context);
                assertEquals(0, current.sleepNeed, context);
                assertEquals(stamp, hunger.lastEatTime, context);
                assertEquals(0, hunger.amountNeeded, context);
                if (tick == spawnTick) {
                    System.out.printf("%d Hz %s tick %d sleep+hunger stamp %.14f%n",
                            hz, mode, tick, current.lastSleepTime);
                }
            }
        } finally {
            entities.release();
            manager.stop();
        }
    }
}
