package toniarts.openkeeper.tools.convert.map;

import java.io.IOException;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.controller.player.PlayerResearchControl;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.data.PlayerSpell;
import toniarts.openkeeper.game.data.ResearchableEntity;
import toniarts.openkeeper.game.data.ResearchableType;
import toniarts.openkeeper.game.listener.PlayerResearchableEntityListener;
import toniarts.openkeeper.tools.convert.map.Variable.ResearchOrder;
import toniarts.openkeeper.tools.convert.map.Variable.ResearchOrder.ResearchOrderType;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;

/** Run against the unmodified OpenKeeper classes, using the same trace as Rust. */
class PlayerResearchParityTest {
    @Test
    void matchesPlayerResearchTrace() throws IOException {
        List<ResearchOrder> order = List.of(
                step(null, 2, 1),
                step(ResearchOrderType.SPELL, 65_545, 1),
                step(ResearchOrderType.SPELL, 44, 1),
                step(ResearchOrderType.SPELL, 8, 10),
                step(ResearchOrderType.SPELL, 9, 4),
                step(ResearchOrderType.DOOR, 2, 3),
                step(ResearchOrderType.ROOM, 2, 2),
                step(ResearchOrderType.TRAP, 5, 2),
                step(ResearchOrderType.SPELL, 9, 90));
        IKwdFile level = (IKwdFile) Proxy.newProxyInstance(
                IKwdFile.class.getClassLoader(), new Class<?>[]{IKwdFile.class},
                (proxy, method, args) -> {
                    if (method.getName().equals("getResearchOrder")) {
                        return order;
                    }
                    throw new UnsupportedOperationException(method.toString());
                });
        Keeper keeper = new Keeper(false, (short) 3);
        var spell9 = new PlayerSpell((short) 9);
        var spell8 = new PlayerSpell((short) 8, true);
        var room = new ResearchableEntity((short) 2, ResearchableType.ROOM);
        var door = new ResearchableEntity((short) 2, ResearchableType.DOOR);
        var trap = new ResearchableEntity((short) 5, ResearchableType.TRAP);
        var unlisted = new ResearchableEntity((short) 3, ResearchableType.ROOM);
        keeper.getAvailableSpells().addAll(List.of(spell9, spell8));
        keeper.getAvailableRooms().addAll(List.of(room, unlisted));
        keeper.getAvailableDoors().add(door);
        keeper.getAvailableTraps().add(trap);

        var trace = new ArrayList<String>();
        trace.add("unlisted " + PlayerResearchControl.getResearchPoints(level, unlisted));
        var control = new PlayerResearchControl(keeper, level);
        var listener = new PlayerResearchableEntityListener() {
            @Override
            public void onEntityAdded(short player, ResearchableEntity item) {
                throw new AssertionError("Unexpected add event from research");
            }

            @Override
            public void onEntityRemoved(short player, ResearchableEntity item) {
                throw new AssertionError("Unexpected removal event from research");
            }

            @Override
            public void onResearchStatusChanged(short player, ResearchableEntity item) {
                trace.add("progress " + player + " " + snapshot(item));
            }
        };
        control.addListener(listener);
        control.addListener(listener);
        control.removeListener(listener);
        control.initialize();
        trace.add("next " + snapshot(keeper.getCurrentResearch()));
        trace.add("tick " + snapshot(control.research(3)));

        var sequence = List.of(spell9, door, room, trap, spell8, spell9);
        int[] points = {1, 3, 2, 2, 10, 4};
        for (int i = 0; i < points.length; i++) {
            trace.add("tick " + snapshot(control.research(points[i])));
            if (i == 0) {
                trace.add("tick " + snapshot(control.research(3)));
            }
            control.completeResearch();
            trace.add("next " + snapshot(keeper.getCurrentResearch()));
            var item = sequence.get(i);
            trace.add("reset " + snapshot(item));
            // The book storage event is intentionally delayed past completeResearch().
            if (item.isDiscovered()) {
                item.setUpgraded(true);
            } else {
                item.setDiscovered(true);
            }
            trace.add("stored " + snapshot(item));
        }

        assertFalse(control.isAnythingToReaseach());
        assertEquals(Files.readAllLines(Path.of(System.getenv("OPENKEEPER_RESEARCH_TRACE"))), trace);
    }

    private static ResearchOrder step(ResearchOrderType type, int id, int points) {
        var step = new ResearchOrder();
        step.setType(type);
        step.setTypeId(id);
        step.setResearchPoints(points);
        return step;
    }

    private static String snapshot(ResearchableEntity item) {
        return item == null ? "-" : item.getResearchableType().name() + ":" + item.getId()
                + ":" + item.getResearch() + ":" + item.isDiscovered() + ":" + item.isUpgraded();
    }
}
