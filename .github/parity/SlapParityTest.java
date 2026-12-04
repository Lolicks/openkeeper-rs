package toniarts.openkeeper.tools.convert.map;

import com.simsilica.es.EntityId;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.component.CreatureAi;
import toniarts.openkeeper.game.component.CreatureComponent;
import toniarts.openkeeper.game.component.CreatureEfficiency;
import toniarts.openkeeper.game.component.CreatureMood;
import toniarts.openkeeper.game.component.CreatureSleep;
import toniarts.openkeeper.game.component.Damage;
import toniarts.openkeeper.game.component.Mobile;
import toniarts.openkeeper.game.component.Owner;
import toniarts.openkeeper.game.component.Slapped;
import toniarts.openkeeper.game.component.SpeedChange;
import toniarts.openkeeper.game.controller.IObjectsController;
import toniarts.openkeeper.game.controller.IPlayerController;
import toniarts.openkeeper.game.controller.creature.CreatureState;
import toniarts.openkeeper.game.controller.player.PlayerStatsControl;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.logic.SlapSystem;
import toniarts.openkeeper.tools.convert.map.Variable.MiscVariable.MiscType;

import static org.junit.jupiter.api.Assertions.assertEquals;

/**
 * The original SlapSystem on a synthetic creature. Fields:
 * name|ticks|slapTicks ('-' none)|moodOther ('-' no component)|sleepNeed|sleeping|expected
 * Expected: efficiency,speed,sleepNeed,moodOther,damage,slapped,speedChange,slappedStat.
 * Creature: slapDamage=7, angerSlap=5, timeSleep=8, speed=2, efficiency=80.
 * Max slap duration is 10 s, 30 ticks/s.
 */
class SlapParityTest {

    private static final int TICKS_PER_SECOND = 30;
    private static final float TPF = 1f / TICKS_PER_SECOND;
    private static final short OWNER = 3;
    private static final short CREATURE_ID = 1;

    @Test
    void matchesSlapTrace() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_SLAP_TRACE")))) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|", -1);
            String actual = replay(fields);
            if (!actual.equals(fields[6])) differences.add(fields[0] + " | " + actual);
        }
        assertEquals(List.of(), differences, "Slap trace mismatches (Java)");
    }

    private static String replay(String[] fields) {
        var data = new DefaultEntityData();
        var level = new GameLevel();
        level.setTicksPerSec(TICKS_PER_SECOND);

        var creature = new Creature();
        creature.setCreatureId(CREATURE_ID);
        creature.getAttributes().setHp(100);
        creature.getAttributes().setSpeed(2f);
        creature.getAttributes().setSlapDamage(7);
        creature.getAttributes().setAngerSlap((short) 5);
        creature.getAttributes().setTimeSleep(8);

        var kwd = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getGameLevel" -> level;
            case "getCreature" -> creature;
            default -> throw new UnsupportedOperationException(m.getName());
        });

        var keeper = new Keeper(false, OWNER);
        var stats = new PlayerStatsControl();
        var player = proxy(IPlayerController.class, (p, m, a) -> switch (m.getName()) {
            case "getKeeper" -> keeper;
            case "getStatsControl" -> stats;
            default -> throw new UnsupportedOperationException(m.getName());
        });
        var objects = proxy(IObjectsController.class, (p, m, a) -> {
            throw new UnsupportedOperationException(m.getName());
        });

        EntityId entity = data.createEntity();
        var creatureComponent = new CreatureComponent();
        creatureComponent.creatureId = CREATURE_ID;
        creatureComponent.speed = 2f;
        data.setComponent(entity, creatureComponent);
        data.setComponent(entity, new Owner(OWNER, OWNER));
        data.setComponent(entity, new Mobile(false, false, false, 2f));
        data.setComponent(entity, new CreatureEfficiency(80));
        data.setComponent(entity, new CreatureSleep(null, 0, 0, Integer.parseInt(fields[4])));
        if (!fields[3].equals("-")) {
            int other = Integer.parseInt(fields[3]);
            data.setComponent(entity, new CreatureMood(0, 0, 0, 0, 0, other));
        }
        data.setComponent(entity, new CreatureAi(0, fields[5].equals("1")
                ? CreatureState.SLEEPING : CreatureState.IDLE, CREATURE_ID));

        var settings = Map.of(
                MiscType.INCREASED_WORK_RATE_DURATION_FROM_SLAPPING_SECONDS,
                misc(MiscType.INCREASED_WORK_RATE_DURATION_FROM_SLAPPING_SECONDS, 10),
                MiscType.MAX_GOLD_PILE_OUTSIDE_TREASURY,
                misc(MiscType.MAX_GOLD_PILE_OUTSIDE_TREASURY, 2000));
        var system = new SlapSystem(data, kwd, List.of(player), settings, objects);

        int ticks = Integer.parseInt(fields[1]);
        var slapTicks = new ArrayList<Integer>();
        if (!fields[2].equals("-")) {
            for (String tick : fields[2].split(",")) slapTicks.add(Integer.parseInt(tick));
        }
        for (int tick = 0; tick < ticks; tick++) {
            if (slapTicks.contains(tick)) {
                data.setComponent(entity, new Slapped(tick / (double) TICKS_PER_SECOND));
            }
            system.processTick(TPF);
        }

        var efficiency = data.getComponent(entity, CreatureEfficiency.class);
        var mobile = data.getComponent(entity, Mobile.class);
        var sleep = data.getComponent(entity, CreatureSleep.class);
        var mood = data.getComponent(entity, CreatureMood.class);
        var damage = data.getComponent(entity, Damage.class);
        boolean slapped = data.getComponent(entity, Slapped.class) != null;
        boolean speedChange = data.getComponent(entity, SpeedChange.class) != null;
        boolean slappedStat = stats.hasSlapped(creature);

        return String.format(Locale.ROOT, "%d,%.1f,%d,%s,%d,%d,%d,%d",
                efficiency.efficiencyPercentage,
                mobile.maxSpeed,
                sleep.sleepNeed,
                mood == null ? "-" : Integer.toString(mood.other),
                damage == null ? 0 : damage.damage,
                slapped ? 1 : 0,
                speedChange ? 1 : 0,
                slappedStat ? 1 : 0);
    }

    private static Variable.MiscVariable misc(MiscType type, int value) {
        var variable = new Variable.MiscVariable();
        variable.setVariableId(type);
        variable.setValue(value);
        return variable;
    }

    private static <T> T proxy(Class<T> type, InvocationHandler call) {
        return type.cast(Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[]{type}, (p, m, a) ->
                switch (m.getName()) {
                    case "hashCode" -> System.identityHashCode(p);
                    case "equals" -> p == a[0];
                    default -> call.invoke(p, m, a);
                }));
    }
}
