package toniarts.openkeeper.tools.convert.map;

import static org.junit.jupiter.api.Assertions.*;

import com.badlogic.gdx.ai.pfa.DefaultGraphPath;
import com.jme3.math.Vector2f;
import java.lang.reflect.Proxy;
import java.util.List;
import java.util.concurrent.atomic.AtomicReference;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.common.RoomInstance;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.controller.creature.ICreatureController;
import toniarts.openkeeper.game.controller.room.IRoomController;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.map.IMapTileInformation;
import toniarts.openkeeper.game.navigation.INavigationService;
import toniarts.openkeeper.game.task.TaskType;
import toniarts.openkeeper.game.task.objective.KillCreatures;
import toniarts.openkeeper.game.task.objective.KillPlayer;
import toniarts.openkeeper.utils.Point;

class ScriptedHeroObjectiveParityTest {
    @Test
    void scriptedPreyTaskFollowsMovingCreatureWithoutCombatTarget() {
        AtomicReference<Point> xy = new AtomicReference<>(new Point(7, 1));
        ICreatureController hero = proxy(ICreatureController.class, (method, args) -> switch (method) {
            case "getCreatureCoordinates" -> new Point(1, 1);
            case "getObjective" -> Thing.HeroParty.Objective.KILL_CREATURES;
            case "getObjectiveTargetPlayerId" -> (short) 3;
            case "getOwnerId" -> (short) 1;
            case "getParty" -> null;
            default -> throw new AssertionError("Script asked the hero about combat: " + method);
        });
        ICreatureController prey = proxy(ICreatureController.class, (method, args) -> switch (method) {
            case "getCreatureCoordinates" -> xy.get();
            case "getOwnerId" -> (short) 3;
            case "isRemoved", "isIncapacitated" -> false;
            default -> throw new AssertionError("Script consulted prey visibility/combat: " + method);
        });
        INavigationService navigation = proxy(INavigationService.class, (method, args) -> {
            assertEquals("isReachable", method);
            assertEquals(new Point(1, 1), args[0]);
            assertEquals(xy.get(), args[1]);
            assertSame(hero, args[2]);
            return true;
        });
        IMapController map = proxy(IMapController.class, (method, args) -> {
            throw new AssertionError(method);
        });

        var order = KillCreatures.create(navigation, map, null, hero, List.of(prey));
        assertNotNull(order);
        assertEquals(TaskType.GO_TO_LOCATION, order.getTaskType());
        assertEquals(new Vector2f(7, 1), order.getTarget(hero));
        xy.set(new Point(8, 4));
        assertEquals(new Vector2f(8, 4), order.getTarget(hero));
        assertTrue(order.isValid(hero));
        order.executeTask(hero, 0f);
        assertFalse(order.isValid(hero));
    }

    @Test
    void scriptedHeartTaskSelectsRoomTileWithoutAssigningAnAttack() {
        var keeper = new Keeper(false, (short) 3);
        keeper.setDungeonHeartLocation(new Point(7, 1));
        var room = new RoomInstance(new Room());
        room.addCoordinates(List.of(new Point(6, 1), new Point(7, 1), new Point(7, 2)));
        var controller = proxy(IRoomController.class, (method, args) -> {
            assertEquals("getRoomInstance", method);
            return room;
        });
        var map = proxy(IMapController.class, (method, args) -> {
            assertEquals("getRoomControllerByCoordinates", method);
            assertEquals(keeper.getDungeonHeartLocation(), args[0]);
            return controller;
        });
        var level = proxy(ILevelInfo.class, (method, args) -> {
            assertEquals("getPlayer", method);
            assertEquals((short) 3, args[0]);
            return keeper;
        });
        var hero = proxy(ICreatureController.class, (method, args) -> switch (method) {
            case "getCreatureCoordinates" -> new Point(1, 1);
            case "getObjective" -> Thing.HeroParty.Objective.KILL_PLAYER;
            case "getObjectiveTargetPlayerId" -> (short) 3;
            case "getOwnerId" -> (short) 1;
            case "getParty" -> null;
            case "isWorker", "isStopped" -> false;
            default -> throw new AssertionError("Heart task assigned combat: " + method);
        });
        var nav = proxy(INavigationService.class, (method, args) -> switch (method) {
            case "findPath" -> {
                assertEquals(new Point(1, 1), args[0]);
                assertEquals(new Point(6, 1), args[1]);
                assertSame(hero, args[2]);
                yield new DefaultGraphPath<IMapTileInformation>();
            }
            default -> throw new AssertionError(method);
        });

        assertTrue(KillPlayer.isTargetPresent(level, (short) 3));
        var task = new KillPlayer(nav, map, level, (short) 3, hero);
        assertNotNull(task.getCurrentTask());
        assertEquals(TaskType.KILL_PLAYER, task.getTaskType());
        assertEquals(new Vector2f(6, 1), task.getTarget(hero));
        assertTrue(task.isValid(hero));
        task.executeTask(hero, 0f);
        assertTrue(task.isValid(hero));
    }

    @FunctionalInterface
    interface Call {
        Object invoke(String method, Object[] args);
    }

    private static <T> T proxy(Class<T> type, Call call) {
        return type.cast(Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[] {type},
                (object, method, args) -> call.invoke(method.getName(), args)));
    }
}
