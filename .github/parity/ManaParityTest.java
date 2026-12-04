package toniarts.openkeeper.tools.convert.map;

import com.simsilica.es.EntityId;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.component.Mana;
import toniarts.openkeeper.game.component.Owner;
import toniarts.openkeeper.game.controller.IPlayerController;
import toniarts.openkeeper.game.controller.player.PlayerManaControl;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.logic.ManaCalculatorLogic;
import toniarts.openkeeper.tools.convert.map.Variable.MiscVariable.MiscType;

import static org.junit.jupiter.api.Assertions.assertEquals;

/**
 * The original ManaCalculatorLogic on synthetic Mana + Owner entities. Fields:
 * name|players (id,maxMana:initialMana;... or -)|steps (tpf/sources;..., sources
 * id:owner:generation,... or -)|expected (mana,gain,loose per player;... / per step).
 */
class ManaParityTest {

    @Test
    void matchesManaTrace() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_MANA_TRACE")))) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|", -1);
            String actual = replay(fields);
            if (!actual.equals(fields[3])) differences.add(fields[0] + " | " + actual);
        }
        assertEquals(List.of(), differences, "Mana trace mismatches (Java)");
    }

    private static String replay(String[] fields) {
        var data = new DefaultEntityData();
        var keepers = new TreeMap<Short, Keeper>();
        var controls = new TreeMap<Short, PlayerManaControl>();
        var controllers = new ArrayList<IPlayerController>();

        if (!fields[1].equals("-")) {
            for (String spec : fields[1].split(";")) {
                String[] parts = spec.split(",", 2);
                short id = Short.parseShort(parts[0]);
                String[] values = parts[1].split(":");
                int maxMana = Integer.parseInt(values[0]);
                int initialMana = Integer.parseInt(values[1]);

                var keeper = new Keeper(false, id);
                keeper.setMana(initialMana);
                var control = new PlayerManaControl(keeper, Map.of(
                        MiscType.MAXIMUM_MANA_THRESHOLD, misc(MiscType.MAXIMUM_MANA_THRESHOLD, maxMana)));
                keepers.put(id, keeper);
                controls.put(id, control);
                controllers.add(proxy(IPlayerController.class, (p, m, a) -> switch (m.getName()) {
                    case "getKeeper" -> keeper;
                    case "getManaControl" -> control;
                    default -> throw new UnsupportedOperationException(m.getName());
                }));
            }
        }

        var steps = fields[2].split(";");
        var ids = new TreeMap<Integer, EntityId>();
        applySources(data, ids, parseSources(steps[0].split("/", 2)[1]));
        var system = new ManaCalculatorLogic(controllers, data);

        var trace = new ArrayList<String>();
        for (int step = 0; step < steps.length; step++) {
            String[] parts = steps[step].split("/", 2);
            if (step > 0) applySources(data, ids, parseSources(parts[1]));
            system.processTick(Float.parseFloat(parts[0]));

            var state = new ArrayList<String>();
            for (Keeper keeper : keepers.values()) {
                state.add(keeper.getMana() + "," + keeper.getManaGain() + "," + keeper.getManaLoose());
            }
            trace.add(state.isEmpty() ? "-" : String.join(";", state));
        }
        return String.join("/", trace);
    }

    private static Map<Integer, int[]> parseSources(String spec) {
        var sources = new TreeMap<Integer, int[]>();
        if (spec.equals("-")) return sources;
        for (String item : spec.split(",")) {
            String[] parts = item.split(":");
            sources.put(Integer.parseInt(parts[0]), new int[]{
                    Integer.parseInt(parts[1]), Integer.parseInt(parts[2])});
        }
        return sources;
    }

    private static void applySources(DefaultEntityData data, Map<Integer, EntityId> ids,
            Map<Integer, int[]> sources) {
        ids.entrySet().removeIf(entry -> {
            if (sources.containsKey(entry.getKey())) return false;
            data.removeEntity(entry.getValue());
            return true;
        });
        for (var entry : sources.entrySet()) {
            EntityId entity = ids.get(entry.getKey());
            if (entity == null) {
                entity = data.createEntity();
                ids.put(entry.getKey(), entity);
            }
            int owner = entry.getValue()[0];
            data.setComponent(entity, new Owner((short) owner, (short) owner));
            data.setComponent(entity, new Mana(entry.getValue()[1]));
        }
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
