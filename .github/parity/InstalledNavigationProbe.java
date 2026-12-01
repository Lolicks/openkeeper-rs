package toniarts.openkeeper.tools.convert.map;

import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.Proxy;
import java.nio.file.Path;
import java.util.StringJoiner;
import java.util.stream.Collectors;
import toniarts.openkeeper.game.controller.DoorsController;
import toniarts.openkeeper.game.controller.IGameTimer;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.controller.MapController;
import toniarts.openkeeper.game.controller.ObjectsController;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.logic.PositionSystem;
import toniarts.openkeeper.game.navigation.NavigationService;
import toniarts.openkeeper.game.navigation.pathfinding.INavigable;
import toniarts.openkeeper.utils.Point;

/** Read local DK2 resources only when run by the user, never in CI. */
public class InstalledNavigationProbe {
    public static void main(String[] args) {
        if (args.length == 1 && args[0].equals("--check-runtime")) {
            new DefaultEntityData().createEntity();
            return;
        }
        if (args.length < 7 || (args.length - 3) % 4 != 0) {
            throw new IllegalArgumentException("<DK2 root> <level.kwd> <player> <x1> <y1> <x2> <y2> [...]");
        }
        var kwd = KwdFile.load(args[0], Path.of(args[1]));
        var players = kwd.getPlayers().values().stream().map(Keeper::new)
                .collect(Collectors.toMap(Keeper::getId, keeper -> keeper));
        var level = (ILevelInfo) Proxy.newProxyInstance(ILevelInfo.class.getClassLoader(), new Class<?>[]{ILevelInfo.class},
                (proxy, method, params) -> switch (method.getName()) {
                    case "getPlayer" -> players.get((short) params[0]);
                    case "getPlayers" -> players;
                    case "getLevelData" -> kwd;
                    default -> throw new UnsupportedOperationException(method.getName());
                });
        var entities = new DefaultEntityData();
        IGameTimer timer = () -> 0;
        var variables = kwd.getVariables();
        var objects = new ObjectsController(kwd, entities, variables, timer, null, level);
        var map = new MapController(kwd, objects, variables, timer, entities, level, null);
        var doors = new DoorsController(kwd, entities, variables, map, null, level);
        var positions = new PositionSystem(map, entities, null, doors, objects);
        var service = new NavigationService(map, positions);
        var mover = new Walker(Short.parseShort(args[2]));
        for (int i = 3; i < args.length; i += 4) {
            var start = new Point(Integer.parseInt(args[i]), Integer.parseInt(args[i + 1]));
            var end = new Point(Integer.parseInt(args[i + 2]), Integer.parseInt(args[i + 3]));
            if (map.getMapData().getTile(start) == null || map.getMapData().getTile(end) == null) {
                throw new IllegalArgumentException("Out of bounds: " + start + " -> " + end);
            }
            service.processTick(0);
            var path = service.findPath(start, end, mover);
            var points = new StringJoiner(";");
            if (path != null) for (var node : path) points.add(display(node.getLocation()));
            System.out.printf("nav %s -> %s reach=%s path=%s%n", display(start), display(end),
                    service.isReachable(start, end, mover), path == null ? "-" : points);
        }
    }

    private static String display(Point p) { return p.x + "," + p.y; }

    private record Walker(short getOwnerId) implements INavigable {
        @Override public boolean canFly() { return false; }
        @Override public boolean canWalkOnWater() { return false; }
        @Override public boolean canWalkOnLava() { return false; }
        @Override public boolean canMoveDiagonally() { return false; }
    }
}
