package toniarts.openkeeper.tools.convert.map;

import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Map;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.controller.GameTimeController;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.data.GameTimer;
import toniarts.openkeeper.game.logic.GameLogicManager;
import toniarts.openkeeper.game.logic.IGameLogicUpdatable;
import toniarts.openkeeper.game.trigger.TriggerControl;

import static org.junit.jupiter.api.Assertions.assertEquals;

/** Relative order inside GameController, at exact binary tpf = 1/8. */
class TriggerClockPhaseParityTest {
    @Test
    void levelTimeAndNamedTimerReachOneInDifferentSlots() throws Exception {
        var trace = Path.of(System.getenv("OPENKEEPER_LAIR_TRACE")).resolveSibling("trigger_clock_phase.trace");
        int cases = 0;
        for (String raw : Files.readAllLines(trace)) {
            String line = raw.strip();
            if (line.isEmpty() || line.startsWith("#")) continue;
            var fields = line.split("\\s+");
            assertEquals(2, fields.length);
            replay(fields[0], Integer.parseInt(fields[1]));
            cases++;
        }
        assertEquals(2, cases);
    }

    private static void replay(String mode, int writesOn) {
        var condition = new TriggerGeneric(null);
        condition.setId(1);
        condition.setIdChild(2);
        condition.setRepeatTimes((short) 1);
        condition.setTargetValueComparison(TriggerGeneric.ComparisonType.EQUAL_TO);
        condition.setUserData("value", 1);
        switch (mode) {
            case "level" -> condition.setType(TriggerGeneric.TargetType.LEVEL_TIME);
            case "timer" -> {
                condition.setType(TriggerGeneric.TargetType.TIMER);
                condition.setUserData("targetId", (short) 5);
                condition.setUserData("flag", (short) 1);
            }
            default -> throw new AssertionError(mode);
        }
        var writeFlag = new TriggerAction(null);
        writeFlag.setId(2);
        writeFlag.setType(TriggerAction.ActionType.FLAG);
        writeFlag.setUserData("flagId", (short) 5);
        writeFlag.setUserData("flag", (short) 8);
        writeFlag.setUserData("value", 42);
        var kwd = (IKwdFile) Proxy.newProxyInstance(IKwdFile.class.getClassLoader(),
                new Class<?>[]{IKwdFile.class}, (p, m, a) -> {
                    if (m.getName().equals("getTriggers")) return Map.of(1, condition, 2, writeFlag);
                    throw new AssertionError(m.getName());
                });
        int[] flag = {0};
        var named = new GameTimer();
        named.initialize();
        var info = (ILevelInfo) Proxy.newProxyInstance(ILevelInfo.class.getClassLoader(),
                new Class<?>[]{ILevelInfo.class}, (p, m, a) -> switch (m.getName()) {
                    case "getLevelData" -> kwd;
                    case "getTimer" -> {
                        assertEquals(5, a[0]);
                        yield named;
                    }
                    case "getFlag" -> {
                        assertEquals(5, a[0]);
                        yield flag[0];
                    }
                    case "setFlag" -> {
                        assertEquals(5, a[0]);
                        flag[0] = (int) a[1];
                        yield null;
                    }
                    default -> throw new AssertionError(m.getName());
                });
        var shared = new GameTimeController();
        var trigger = new TriggerControl(null, info, shared, null, null, 1);
        var delegates = new IGameLogicUpdatable() {
            public void start() {}
            public void stop() {}
            public void processTick(float dt) {
                named.update(dt);
                trigger.update(dt);
            }
        };
        var manager = new GameLogicManager(delegates, shared);
        manager.start();
        try {
            for (int tick = 1; tick <= 11; tick++) {
                manager.processTick(1f / 8);
                String ctx = mode + " tick " + tick;
                assertEquals(tick / 8f, named.getTime(), ctx);
                assertEquals(tick / 8d, shared.getGameTime(), ctx);
                assertEquals(tick < writesOn ? 0 : 42, flag[0], ctx);
            }
            System.out.printf("%s writes flag at tick %d%n", mode, writesOn);
        } finally {
            manager.stop();
        }
    }
}
