package toniarts.openkeeper.tools.convert.map;

import com.badlogic.gdx.math.Vector2;
import com.simsilica.es.EntityId;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collections;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Random;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.common.RoomInstance;
import toniarts.openkeeper.game.component.DoorComponent;
import toniarts.openkeeper.game.component.Owner;
import toniarts.openkeeper.game.controller.DoorsController;
import toniarts.openkeeper.game.controller.IGameController;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.controller.IObjectsController;
import toniarts.openkeeper.game.controller.RoomControllerFactory;
import toniarts.openkeeper.game.controller.creature.DoorAttackTarget;
import toniarts.openkeeper.game.controller.room.IRoomController;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.listener.MapListener;
import toniarts.openkeeper.game.logic.PositionSystem;
import toniarts.openkeeper.game.map.IMapDataInformation;
import toniarts.openkeeper.game.map.IMapTileInformation;
import toniarts.openkeeper.game.navigation.NavigationService;
import toniarts.openkeeper.game.navigation.pathfinding.INavigable;
import toniarts.openkeeper.game.navigation.steering.SteeringUtils;
import toniarts.openkeeper.utils.Point;
import toniarts.openkeeper.utils.Utils;

import static org.junit.jupiter.api.Assertions.assertEquals;

/** Real NavigationService on the same synthetic map and inputs as Rust. */
class NavigationParityTest {
    private final DefaultEntityData entities = new DefaultEntityData();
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
    private MapListener doorFallListener;
    private PositionSystem positions;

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
            case "addListener" -> { doorFallListener = (MapListener) args[0]; yield null; }
            default -> throw new UnsupportedOperationException(name);
        });
        var doors = setupDoors(map);
        positions = new PositionSystem(map, entities, null, doors, null);
        var service = new NavigationService(map, positions);
        var rng = (Random) Utils.getRandom();
        var mismatches = new ArrayList<String>();
        for (String line : lines.subList(split + 1, lines.size())) {
            String[] input = line.split(" ");
            var mover = new Mover(input[1], positions);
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
                case "plan" -> {
                    var path = service.findPath(start, end, mover);
                    if (path == null) yield "-";
                    var tiles = new ArrayList<Point>();
                    path.forEach(tile -> tiles.add(tile.getLocation()));
                    int index = DoorAttackTarget.getDoorIndex(tiles, tile -> {
                        var door = positions.getBlockingDoor(tile.x, tile.y, mover.getOwnerId());
                        return door != null && mover.canBreakDoor(door);
                    });
                    if (index == DoorAttackTarget.ADJACENT_DOOR_INDEX) yield "door:" + display(tiles.get(index));
                    Point target = end;
                    Point face = null;
                    if (index > DoorAttackTarget.ADJACENT_DOOR_INDEX) {
                        face = tiles.get(index);
                        target = tiles.get(index - 1);
                        path = DoorAttackTarget.stopBefore(path, index);
                    }
                    var points = SteeringUtils.pathToList(path);
                    if (face == null) {
                        SteeringUtils.pathToPosition(points, new Vector2(start.x + 0.25f, start.y + 0.125f),
                                new Vector2(end.x - 0.25f, end.y + 0.125f));
                    }
                    yield display(target) + "/" + display(face) + "/" + String.join(";", points.stream()
                            .map(p -> String.format(Locale.ROOT, "%.3f,%.3f", p.x, p.y)).toList());
                }
                case "step" -> {
                    Float cost = mover.getCost(tile(start), tile(end), map, positions);
                    yield cost == null ? "-" : String.format(Locale.ROOT, "%.1f", cost);
                }
                case "reach" -> Boolean.toString(service.isReachable(start, end, mover));
                case "random", "random-room" -> {
                    rng.setSeed(end.y);
                    yield display(input[0].equals("random") ? service.findRandomAccessibleTile(start, end.x, mover)
                            : service.findRandomTileInRoom(start, end.x, mover));
                }
                case "draw" -> Integer.toString(rng.nextInt(end.x));
                case "tick" -> {
                    positions.processTick(0);
                    service.processTick(0);
                    yield "-";
                }
                case "door" -> Boolean.toString(positions.getEntitiesInLocation(start).stream().anyMatch(doors::isValidEntity));
                case "build" -> {
                    EntityId id = positions.getEntitiesInLocation(start).stream().filter(doors::isValidEntity).findFirst().orElseThrow();
                    doors.buildDoor(id);
                    yield Boolean.toString(!entities.getComponent(id, DoorComponent.class).blueprint);
                }
                case "toggle" -> {
                    EntityId id = positions.getEntitiesInLocation(start).stream().filter(doors::isValidEntity).findFirst().orElseThrow();
                    var door = entities.getComponent(id, DoorComponent.class);
                    // Same state transition as GameWorldController.interact, without input/render plumbing.
                    if (door.blueprint || entities.getComponent(id, Owner.class).ownerId != mover.getOwnerId()) yield "false";
                    entities.setComponent(id, new DoorComponent(door.doorId, !door.locked, false));
                    yield "true";
                }
                case "dig" -> {
                    var row = new StringBuilder(rows[start.y]);
                    row.setCharAt(start.x, '.');
                    rows[start.y] = row.toString();
                    doorFallListener.onTilesChange(List.of(start));
                    yield "-";
                }
                case "sell" -> Boolean.toString(doors.sellDoor(positions.getEntitiesInLocation(start), mover.getOwnerId()).isPresent());
                default -> throw new IllegalArgumentException(line);
            };
            if (!input[6].equals(actual)) mismatches.add(line + " (Java: " + actual + ")");
        }
        assertEquals(List.of(), mismatches, "Navigation trace mismatches");
    }

    private DoorsController setupDoors(IMapController map) {
        var placed = new ArrayList<Thing.Door>();
        for (int y = 0; y < rows.length; y++) {
            for (int x = 0; x < rows[y].length(); x++) {
                char tag = rows[y].charAt(x);
                if ("DLBCRU".indexOf(tag) < 0) continue;
                var door = new Thing.Door();
                door.setPosX(x);
                door.setPosY(y);
                door.setDoorId((short) (tag == 'R' ? 2 : 1));
                door.setPlayerId((short) (tag == 'U' ? 4 : 3));
                door.setFlag(switch (tag) {
                    case 'L' -> Thing.Door.DoorFlag.LOCKED;
                    case 'B' -> Thing.Door.DoorFlag.BLUEPRINT;
                    default -> Thing.Door.DoorFlag.NONE;
                });
                placed.add(door);
            }
        }
        var wooden = DoorFixtures.door((short) 1, 100, 50);
        var barricade = DoorFixtures.door((short) 2, 100, Door.DoorFlag.IS_BARRICADE);
        var kwd = stub(IKwdFile.class, (name, args) -> switch (name) {
            case "getThings" -> placed;
            case "getDoorById" -> (int) args[0] == 2 ? barricade : wooden;
            default -> throw new UnsupportedOperationException(name);
        });
        var game = stub(IGameController.class, (name, args) -> switch (name) {
            case "getEntityLookupService" -> positions;
            default -> throw new UnsupportedOperationException(name);
        });
        var level = stub(ILevelInfo.class, (name, args) -> switch (name) {
            case "getPlayer" -> new Keeper(false, (short) args[0]);
            default -> throw new UnsupportedOperationException(name);
        });
        var sellShare = Variable.MiscVariable.MiscType.ROOM_SELL_VALUE_PERCENTAGE_OF_COST;
        return new DoorsController(kwd, entities, Map.of(sellShare, DoorFixtures.miscVariable(sellShare, 50)), map, game, level);
    }

    private void setupRooms() {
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
            case "getOwnerId" -> (short) 3;
            default -> throw new UnsupportedOperationException(name);
        }));
    }

    private static Terrain terrain(int id, Terrain.TerrainFlag flag) {
        return TerrainFixtures.terrain((short) id, TerrainFixtures.flags(flag), 0, 0, 0, (short) 0);
    }

    private static String display(Point p) {
        return p == null ? "-" : p.x + "," + p.y;
    }

    private record Mover(String type, PositionSystem positions) implements INavigable {
        @Override public short getOwnerId() {
            return (short) ((type.equals("enemy") || type.equals("breaker") || type.equals("partial")) ? 4 : 3);
        }
        @Override public boolean canFly() { return type.equals("flyer"); }
        @Override public boolean canMoveDiagonally() { return canFly(); }
        @Override public boolean canWalkOnWater() { return type.equals("swimmer"); }
        @Override public boolean canWalkOnLava() { return type.equals("lava"); }
        @Override public boolean canBreakDoor(EntityId door) {
            return type.equals("breaker") || (type.equals("partial") && positions.getEntityLocation(door) != null
                    && positions.getEntityLocation(door).getLocation().equals(new Point(2, 7)));
        }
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
