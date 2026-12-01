package toniarts.openkeeper.tools.convert.map;

import com.simsilica.es.EntityId;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collections;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.common.RoomInstance;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.controller.IObjectsController;
import toniarts.openkeeper.game.controller.RoomControllerFactory;
import toniarts.openkeeper.game.controller.room.IRoomController;
import toniarts.openkeeper.game.logic.IEntityPositionLookup;
import toniarts.openkeeper.game.map.IMapDataInformation;
import toniarts.openkeeper.game.map.IMapTileInformation;
import toniarts.openkeeper.game.navigation.NavigationService;
import toniarts.openkeeper.game.navigation.pathfinding.INavigable;
import toniarts.openkeeper.utils.Point;

import static org.junit.jupiter.api.Assertions.assertEquals;

/** Real NavigationService on the same synthetic map and inputs as Rust. */
class NavigationParityTest {
    private final Map<Point, IMapTileInformation> tiles = new HashMap<>();
    private final Map<Point, IRoomController> rooms = new HashMap<>();
    private final Map<Character, Terrain> terrain = Map.of(
            '.', terrain(1, Terrain.TerrainFlag.OWNABLE),
            '#', terrain(2, Terrain.TerrainFlag.SOLID),
            '~', terrain(3, Terrain.TerrainFlag.WATER),
            '=', terrain(4, Terrain.TerrainFlag.LAVA),
            'P', terrain(15, Terrain.TerrainFlag.ROOM),
            'H', terrain(16, Terrain.TerrainFlag.ROOM),
            'I', terrain(17, Terrain.TerrainFlag.ROOM),
            'F', terrain(18, Terrain.TerrainFlag.ROOM),
            'Q', terrain(19, Terrain.TerrainFlag.ROOM));
    private String[] rows;

    @Test
    void matchesNavigationTrace() throws Exception {
        var lines = Files.readAllLines(Path.of(System.getenv("OPENKEEPER_NAVIGATION_TRACE")));
        int split = lines.indexOf("");
        rows = lines.subList(0, split).toArray(String[]::new);
        setupRooms();
        var data = stub(IMapDataInformation.class, (name, args) -> switch (name) {
            case "getWidth" -> rows[0].length();
            case "getHeight" -> rows.length;
            case "getTile" -> tile(args.length == 1 ? (Point) args[0] : new Point((int) args[0], (int) args[1]));
            default -> throw new UnsupportedOperationException(name);
        });
        var map = stub(IMapController.class, (name, args) -> switch (name) {
            case "getMapData" -> data;
            case "getTerrain" -> terrain.getOrDefault(at(((IMapTileInformation) args[0]).getLocation()), terrain.get('.'));
            case "getRoomControllerByCoordinates" -> rooms.get((Point) args[0]);
            default -> throw new UnsupportedOperationException(name);
        });
        // The synthetic lookup returns the blocking door, not a blueprint or unsupported door.
        var doors = stub(IEntityPositionLookup.class, (name, args) -> {
            if (!name.equals("getBlockingDoor")) throw new UnsupportedOperationException(name);
            Point p = new Point((int) args[0], (int) args[1]);
            char tag = at(p);
            return tag == 'L' || (tag == 'D' && (short) args[2] != 3)
                    ? new EntityId(p.y * rows[0].length() + p.x) : null;
        });
        var service = new NavigationService(map, doors);
        for (String line : lines.subList(split + 1, lines.size())) {
            String[] input = line.split(" ");
            var mover = new Mover(input[1]);
            var start = new Point(Integer.parseInt(input[2]), Integer.parseInt(input[3]));
            var end = new Point(Integer.parseInt(input[4]), Integer.parseInt(input[5]));
            String actual = switch (input[0]) {
                case "path" -> {
                    var path = service.findPath(start, end, mover);
                    if (path == null) yield "-";
                    var points = new ArrayList<String>();
                    for (var node : path) points.add(display(node.getLocation()));
                    yield String.join(";", points);
                }
                case "step" -> {
                    Float cost = mover.getCost(tile(start), tile(end), map, doors);
                    yield cost == null ? "-" : String.format(Locale.ROOT, "%.1f", cost);
                }
                case "reach" -> Boolean.toString(service.isReachable(start, end, mover));
                case "random" -> display(service.findRandomAccessibleTile(start, end.x, mover));
                default -> throw new IllegalArgumentException(line);
            };
            assertEquals(input[6], actual, line);
        }
    }

    private void setupRooms() {
        var entities = new DefaultEntityData();
        var objects = stub(IObjectsController.class, (name, args) -> switch (name) {
            case "loadObject" -> entities.createEntity();
            default -> throw new UnsupportedOperationException(name);
        });
        var maxGold = new Variable.MiscVariable();
        maxGold.setVariableId(Variable.MiscVariable.MiscType.MAX_GOLD_PER_DUNGEON_HEART_TILE);
        maxGold.setValue(0);
        for (char tag : "PHIFQ".toCharArray()) {
            var definition = new Room();
            definition.setRoomId(terrain.get(tag).getTerrainId());
            definition.setName(switch (tag) {
                case 'P' -> "Portal";
                case 'H' -> "Dungeon Heart";
                case 'I' -> "Prison";
                case 'F' -> "Combat Pit";
                default -> "Double Quad";
            });
            var construction = switch (tag) {
                case 'P' -> Room.TileConstruction._3_BY_3;
                case 'H' -> Room.TileConstruction._5_BY_5_ROTATED;
                default -> Room.TileConstruction.DOUBLE_QUAD;
            };
            definition.setTileConstruction(construction);
            definition.setFlags(EnumSet.noneOf(Room.RoomFlag.class));
            definition.setObjects(Collections.nCopies(8, (short) 0));
            var instance = new RoomInstance(definition);
            instance.setOwnerId((short) 3);
            instance.setWallSections(java.util.List.of());
            var points = new ArrayList<Point>();
            for (int y = 0; y < rows.length; y++) {
                for (int x = 0; x < rows[y].length(); x++) {
                    if (rows[y].charAt(x) == tag) {
                        var p = new Point(x, y);
                        instance.addCoordinate(p);
                        points.add(p);
                    }
                }
            }
            var controller = RoomControllerFactory.constructRoom(entities, null, instance, objects,
                    Map.of(maxGold.getVariableId(), maxGold), () -> 0);
            if (construction == Room.TileConstruction.DOUBLE_QUAD) controller.construct();
            for (var p : points) rooms.put(p, controller);
        }
    }

    private char at(Point p) {
        return rows[p.y].charAt(p.x);
    }

    private IMapTileInformation tile(Point p) {
        if (p.x < 0 || p.y < 0 || p.y >= rows.length || p.x >= rows[0].length()) return null;
        return tiles.computeIfAbsent(p, point -> stub(IMapTileInformation.class, (name, args) -> switch (name) {
            case "getLocation" -> point;
            case "getX" -> point.x;
            case "getY" -> point.y;
            case "getIndex" -> point.y * rows[0].length() + point.x;
            default -> throw new UnsupportedOperationException(name);
        }));
    }

    private static Terrain terrain(int id, Terrain.TerrainFlag flag) {
        return TerrainFixtures.terrain((short) id, TerrainFixtures.flags(flag), 0, 0, 0, (short) 0);
    }

    private static String display(Point p) {
        return p == null ? "-" : p.x + "," + p.y;
    }

    private record Mover(String type) implements INavigable {
        @Override public short getOwnerId() {
            return (short) ((type.equals("enemy") || type.equals("breaker")) ? 4 : 3);
        }
        @Override public boolean canFly() { return type.equals("flyer"); }
        @Override public boolean canMoveDiagonally() { return canFly(); }
        @Override public boolean canWalkOnWater() { return type.equals("swimmer"); }
        @Override public boolean canWalkOnLava() { return type.equals("lava"); }
        @Override public boolean canBreakDoor(EntityId door) { return type.equals("breaker"); }
    }

    @FunctionalInterface
    private interface Answer {
        Object answer(String name, Object[] args);
    }

    private static <T> T stub(Class<T> type, Answer answer) {
        return type.cast(Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[]{type}, (proxy, method, args) ->
                switch (method.getName()) {
                    case "hashCode" -> System.identityHashCode(proxy);
                    case "equals" -> proxy == args[0];
                    default -> answer.answer(method.getName(), args);
                }));
    }
}
