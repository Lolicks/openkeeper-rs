package toniarts.openkeeper.tools.convert.map;

import com.jme3.math.Vector2f;
import com.simsilica.es.base.DefaultEntityData;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.function.Function;
import java.util.Random;
import java.util.regex.Pattern;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.component.CreatureComponent;
import toniarts.openkeeper.game.component.Gold;
import toniarts.openkeeper.game.component.Navigation;
import toniarts.openkeeper.game.component.ObjectComponent;
import toniarts.openkeeper.game.component.Owner;
import toniarts.openkeeper.game.component.Placeable;
import toniarts.openkeeper.game.component.Position;
import toniarts.openkeeper.game.component.TaskComponent;
import toniarts.openkeeper.game.controller.CreaturesController;
import toniarts.openkeeper.game.controller.IDoorsController;
import toniarts.openkeeper.game.controller.IGameController;
import toniarts.openkeeper.game.controller.IGameTimer;
import toniarts.openkeeper.game.controller.IGameWorldController;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.controller.IPlayerController;
import toniarts.openkeeper.game.controller.MapController;
import toniarts.openkeeper.game.controller.ObjectsController;
import toniarts.openkeeper.game.controller.creature.CreatureController;
import toniarts.openkeeper.game.controller.object.ObjectController;
import toniarts.openkeeper.game.controller.player.PlayerGoldControl;
import toniarts.openkeeper.game.controller.room.AbstractRoomController.ObjectType;
import toniarts.openkeeper.game.controller.room.IRoomController;
import toniarts.openkeeper.game.controller.room.storage.IRoomObjectControl;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.data.ResearchableType;
import toniarts.openkeeper.game.event.GameEventService;
import toniarts.openkeeper.game.logic.MovementSystem;
import toniarts.openkeeper.game.logic.PositionSystem;
import toniarts.openkeeper.game.navigation.NavigationService;
import toniarts.openkeeper.game.task.TaskManager;
import toniarts.openkeeper.game.task.TaskType;
import toniarts.openkeeper.game.task.worker.FetchObjectTask;
import toniarts.openkeeper.tools.convert.map.Terrain.TerrainFlag;
import toniarts.openkeeper.tools.convert.map.Variable.MiscVariable;
import toniarts.openkeeper.tools.convert.map.Variable.MiscVariable.MiscType;
import toniarts.openkeeper.utils.Point;
import toniarts.openkeeper.utils.Utils;
import toniarts.openkeeper.utils.WorldUtils;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static toniarts.openkeeper.tools.convert.map.TileSelectionParityTest.proxy;

/** Real tag events, dig tasks, movement and positioned gold without other work. */
class DigWorkParityTest {
    private static final short OWNER = 3;
    private static final int HZ = 4;
    private static final Pattern ORDER = Pattern.compile("(\\d+)([+-])(\\d+),(\\d+)");

    @Test
    void matchesDigWork() throws Exception {
        var differences = new ArrayList<String>();
        for (String line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_DIG_WORK_TRACE")))) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|", -1);
            String actual = replay(fields);
            if (!fields[6].equals(actual)) differences.add(fields[0] + " | " + actual);
        }
        assertEquals(List.of(), differences, "Dig work trace mismatches (Java transitions)");
    }

    @Test
    void matchesFetchObjectPickupPriority() throws Exception {
        var pairClass = Class.forName("toniarts.openkeeper.game.task.TaskManager$TaskWorkerPriority");
        var pairConstructor = pairClass.getDeclaredConstructor(
                toniarts.openkeeper.game.task.Task.class,
                toniarts.openkeeper.game.controller.creature.ICreatureController.class,
                int.class, java.util.function.Consumer.class);
        pairConstructor.setAccessible(true);
        var comparatorClass = Class.forName("toniarts.openkeeper.game.task.TaskWorkerPriorityComparator");
        var comparatorConstructor = comparatorClass.getDeclaredConstructor();
        comparatorConstructor.setAccessible(true);
        var comparator = comparatorConstructor.newInstance();
        var compare = comparatorClass.getDeclaredMethod("compare", pairClass, pairClass);
        compare.setAccessible(true);

        int cases = 0;
        var start = new Point(6, 5);
        for (String line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_DIG_WORK_TRACE")))) {
            if (!line.startsWith("# pickup|")) continue;
            cases++;
            var fields = line.substring("# pickup|".length()).split("\\|");
            assertEquals(6, fields.length, line);
            var data = new DefaultEntityData();
            var near = fetchObject(data, new Point(5, 5), Short.parseShort(fields[1]));
            var far = fetchObject(data, new Point(3, 5), Short.parseShort(fields[2]));
            int nearPoints = WorldUtils.calculateDistance(start, near.getTaskLocation()) + near.getPriority();
            int farPoints = WorldUtils.calculateDistance(start, far.getTaskLocation()) + far.getPriority();
            assertEquals(Integer.parseInt(fields[3]), nearPoints, fields[0]);
            assertEquals(Integer.parseInt(fields[4]), farPoints, fields[0]);
            var nearPair = pairConstructor.newInstance(near, null, nearPoints, null);
            var farPair = pairConstructor.newInstance(far, null, farPoints, null);
            int order = (int) compare.invoke(comparator, nearPair, farPair);
            assertEquals(fields[5], order < 0 ? "near" : order > 0 ? "far" : "tie", fields[0]);
        }
        assertEquals(4, cases, "shared pickup priority scenarios");
    }

    private static FetchObjectTask fetchObject(DefaultEntityData data, Point tile, short priority) {
        var entity = data.createEntity();
        data.setComponent(entity, new Position(0, WorldUtils.pointToVector3f(tile)));
        var definition = new GameObject();
        definition.setPickUpPriority(priority);
        var object = new ObjectController(entity, data, definition, null, null, null, HZ);
        return new FetchObjectTask(null, null, null, object, OWNER);
    }

    @Test
    void matchesFetchObjectReachability() throws Exception {
        int cases = 0;
        for (String line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_DIG_WORK_TRACE")))) {
            if (!line.startsWith("# fetch-path|")) continue;
            cases++;
            var fields = line.substring("# fetch-path|".length()).split("\\|");
            assertEquals(5, fields.length, line);
            int wall = Integer.parseInt(fields[1]);
            String row = ".".repeat(wall) + "#" + ".".repeat(11 - wall);
            var scene = scene(String.join("/", java.util.Collections.nCopies(8, row)), "6,5,0");
            try {
                var worker = scene.imps.getFirst();
                assertEquals(new Point(6, 5), worker.getCreatureCoordinates(), line);
                for (int i = 2; i <= 3; i++) {
                    var crate = looseCrate(scene, new Point(Integer.parseInt(fields[i]), 5));
                    assertEquals(true, crate.isValid(worker), line);
                    scene.tasks.addTask(OWNER, crate);
                }
                var feedback = new ArrayList<Boolean>();
                scene.tasks.addToUnemployedWorkerQueue(worker, feedback::add);
                scene.tasks.processUnemployedWorkerQueue();
                var assigned = worker.getAssignedTask();
                assertEquals(List.of(!fields[4].equals("-")), feedback, line);
                if (assigned != null) assertEquals(TaskType.FETCH_OBJECT, assigned.getTaskType(), line);
                assertEquals(fields[4], assigned == null ? "-" : Integer.toString(assigned.getTaskLocation().x), line);
            } finally {
                scene.tasks.stop();
                scene.positions.stop();
            }
        }
        assertEquals(7, cases, "shared fetch path scenarios");
    }

    @Test
    void matchesFetchObjectClaimExclusivity() throws Exception {
        int cases = 0;
        for (String line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_DIG_WORK_TRACE")))) {
            if (!line.startsWith("# fetch-claim|")) continue;
            cases++;
            var fields = line.substring("# fetch-claim|".length()).split("\\|");
            assertEquals(8, fields.length, line);
            String row = ".".repeat(12);
            var scene = scene(String.join("/", java.util.Collections.nCopies(8, row)),
                    fields[1] + ",5,0;" + fields[2] + ",5,0");
            try {
                for (int i = 3; i <= 4; i++) {
                    if (fields[i].equals("-")) continue;
                    var crate = looseCrate(scene, new Point(Integer.parseInt(fields[i]), 5));
                    scene.tasks.addTask(OWNER, crate);
                }
                var a = scene.imps.get(0);
                var b = scene.imps.get(1);
                var aFeedback = new ArrayList<Boolean>();
                var bFeedback = new ArrayList<Boolean>();
                scene.tasks.addToUnemployedWorkerQueue(a, aFeedback::add);
                scene.tasks.addToUnemployedWorkerQueue(b, bFeedback::add);
                scene.tasks.processUnemployedWorkerQueue();
                assertEquals(fields[5], pickupX(a), line);
                assertEquals(fields[6], pickupX(b), line);
                assertEquals(List.of(!fields[5].equals("-")), aFeedback, line);
                assertEquals(List.of(!fields[6].equals("-")), bFeedback, line);
                if (!fields[7].equals(">")) {
                    scene.tasks.addToUnemployedWorkerQueue(b, bFeedback::add);
                    scene.tasks.processUnemployedWorkerQueue();
                    assertEquals("-", pickupX(b), line);
                    a.unassingCurrentTask();
                    scene.tasks.addToUnemployedWorkerQueue(b, bFeedback::add);
                    scene.tasks.processUnemployedWorkerQueue();
                    assertEquals(fields[7], pickupX(b), line);
                    assertEquals(List.of(false, false, true), bFeedback, line);
                }
            } finally {
                scene.tasks.stop();
                scene.positions.stop();
            }
        }
        assertEquals(3, cases, "shared fetch claim scenarios");
    }

    private static String pickupX(CreatureController creature) {
        var task = creature.getAssignedTask();
        if (task == null) return "-";
        assertEquals(TaskType.FETCH_OBJECT, task.getTaskType());
        return Integer.toString(task.getTaskLocation().x);
    }

    @Test
    void matchesFetchObjectEligibility() throws Exception {
        int cases = 0;
        var row = ".".repeat(12);
        String layout = String.join("/", java.util.Collections.nCopies(8, row));
        for (String line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_DIG_WORK_TRACE")))) {
            if (!line.startsWith("# fetch-eligible|")) continue;
            cases++;
            var fields = line.substring("# fetch-eligible|".length()).split("\\|");
            assertEquals(6, fields.length, line);
            short objectOwner = Short.parseShort(fields[1]);
            short tileOwner = Short.parseShort(fields[2]);
            boolean placeable = fields[3].equals("1");
            var crate = LibraryResearchParityTest.definition(40, GameObject.ObjectFlag.OBJECT_TYPE_CRATE);
            if (placeable) crate.getFlags().add(GameObject.ObjectFlag.PLACEABLE);
            if (fields[4].equals("1")) crate.getFlags().add(GameObject.ObjectFlag.CAN_BE_PICKED_UP);
            crate.setPickUpPriority((short) 25);

            // Only capacity is synthetic; both players have one room with free crate storage.
            var roomCapacity = proxy(IRoomObjectControl.class, (p, m, a) -> switch (m.getName()) {
                case "isFullCapacity" -> false;
                default -> throw new AssertionError(m.getName());
            });
            var room = proxy(IRoomController.class, (p, m, a) -> switch (m.getName()) {
                case "getObjectControl" -> roomCapacity;
                default -> throw new AssertionError(m.getName());
            });
            var scene = scene(layout, "6,5,0,3;7,5,0,4", Map.of((short) 40, crate),
                    map -> proxy(IMapController.class, (p, m, a) -> {
                        if (m.getName().equals("getRoomsByFunction")) {
                            assertEquals(ObjectType.CRATE, a[0], line);
                            short owner = (short) a[1];
                            return owner == 3 || owner == 4 ? List.of(room) : List.of();
                        }
                        return m.invoke(map, a);
                    }));
            try {
                var tile = scene.map.getMapData().getTile(5, 5);
                tile.setOwnerId(tileOwner);
                var entity = scene.objects.addRoomCrate((short) 40, objectOwner, 5, 5,
                        ResearchableType.TRAP, (short) 1);
                assertEquals(objectOwner, scene.data.getComponent(entity, Owner.class).ownerId, line);
                assertEquals(tileOwner, tile.getOwnerId(), line);
                assertEquals(placeable, scene.data.getComponent(entity, Placeable.class) != null, line);
                var object = scene.objects.createController(entity);
                var accepted = new ArrayList<Short>();
                var assigned = new ArrayList<Short>();
                for (var worker : scene.imps) {
                    short owner = worker.getOwnerId();
                    assertEquals(placeable && owner == tileOwner, object.isPickableByPlayerCreature(owner), line);
                    scene.tasks.addToUnemployedWorkerQueue(worker, found -> {
                        if (found) accepted.add(owner);
                    });
                }
                // Discover the spawned object as the real task manager does. Do not pre-add a Fetch task.
                scene.tasks.processTick(1f / HZ);
                scene.tasks.processUnemployedWorkerQueue();
                for (var worker : scene.imps) {
                    if (worker.getAssignedTask() == null) continue;
                    assertEquals("5", pickupX(worker), line);
                    assigned.add(worker.getOwnerId());
                }
                List<Short> expected = fields[5].equals("-") ? List.of() : List.of(Short.parseShort(fields[5]));
                assertEquals(expected, assigned, line);
                assertEquals(expected, accepted, line);
            } finally {
                scene.tasks.stop();
                scene.positions.stop();
            }
        }
        assertEquals(8, cases, "shared fetch eligibility scenarios");
    }

    // A free storage slot is a precondition. Navigation and assignment run in the Java engine.
    private static FetchObjectTask looseCrate(Scene scene, Point tile) {
        scene.map.getMapData().getTile(tile).setOwnerId(OWNER);
        var capacity = proxy(IRoomObjectControl.class, (p, m, a) -> switch (m.getName()) {
            case "isFullCapacity" -> false;
            default -> throw new AssertionError(m.getName());
        });
        var room = proxy(IRoomController.class, (p, m, a) -> switch (m.getName()) {
            case "getObjectControl" -> capacity;
            default -> throw new AssertionError(m.getName());
        });
        var map = proxy(IMapController.class, (p, m, a) -> switch (m.getName()) {
            case "getMapData" -> scene.map.getMapData();
            case "getRoomsByFunction" -> List.of(room);
            default -> throw new AssertionError(m.getName());
        });
        var entity = scene.data.createEntity();
        scene.data.setComponents(entity, new Position(0, WorldUtils.pointToVector3f(tile)),
                new ObjectComponent((short) 40, ObjectType.CRATE), new Placeable());
        var definition = new GameObject();
        definition.setPickUpPriority((short) 25);
        var object = new ObjectController(entity, scene.data, definition, null, map, null, HZ);
        return new FetchObjectTask(scene.tasks, scene.navigation, map, object, OWNER);
    }

    private record Scene(MapController map, DefaultEntityData data, PositionSystem positions,
            NavigationService navigation, TaskManager tasks, List<CreatureController> imps, double[] time,
            ObjectsController objects) {}

    private static Scene scene(String layout, String workers) throws Exception {
        return scene(layout, workers, Map.of(), map -> map);
    }

    private static Scene scene(String layout, String workers, Map<Short, GameObject> definitions,
            Function<MapController, IMapController> taskMap) throws Exception {
        var gameMap = map(layout);
        var terrains = Map.of(
                (short) 1, terrain(1, 20, 0, TerrainFlag.SOLID, TerrainFlag.IMPENETRABLE),
                (short) 2, terrain(2, 20, 0),
                (short) 3, terrain(3, 9, 0, TerrainFlag.SOLID, TerrainFlag.TAGGABLE),
                (short) 4, terrain(4, 10, 21, TerrainFlag.SOLID, TerrainFlag.TAGGABLE),
                (short) 5, terrain(5, 10, 1, TerrainFlag.SOLID, TerrainFlag.TAGGABLE, TerrainFlag.IMPENETRABLE));
        var definition = imp();
        var placements = new ArrayList<Thing.KeeperCreature>();
        for (var spec : workers.split(";")) {
            var start = spec.split(",");
            var placement = new Thing.KeeperCreature();
            placement.setPosX(Integer.parseInt(start[0]));
            placement.setPosY(Integer.parseInt(start[1]));
            placement.setGoldHeld(Integer.parseInt(start[2]));
            placement.setCreatureId(definition.getId());
            placement.setPlayerId(start.length == 4 ? Short.parseShort(start[3]) : OWNER);
            placement.setLevel((short) 1);
            placement.setInitialHealth(100);
            placement.setFlags(EnumSet.noneOf(Thing.Creature.CreatureFlag.class));
            placements.add(placement);
        }
        var levelData = new GameLevel();
        levelData.setTicksPerSec(HZ);
        var gold = LibraryResearchParityTest.definition(1, GameObject.ObjectFlag.OBJECT_TYPE_GOLD);
        var kwd = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getMap" -> gameMap;
            case "getTerrain" -> terrains.get(((Number) a[0]).shortValue());
            case "getThings" -> a[0] == Thing.KeeperCreature.class ? placements : List.of();
            case "getGameLevel" -> levelData;
            case "getCreature", "getImp" -> definition;
            case "getCreatureStats" -> null;
            case "getObject" -> definitions.getOrDefault(((Number) a[0]).shortValue(), gold);
            default -> throw new AssertionError(m.getName());
        });

        var keepers = new TreeMap<Short, Keeper>();
        for (var placement : placements) {
            keepers.computeIfAbsent(placement.getPlayerId(), owner -> new Keeper(false, owner));
        }
        var players = keepers.values().stream().map(keeper -> {
            var wallet = new PlayerGoldControl(keeper);
            return proxy(IPlayerController.class, (p, m, a) -> switch (m.getName()) {
                case "getKeeper" -> keeper;
                case "getGoldControl" -> wallet;
                default -> throw new AssertionError(m.getName());
            });
        }).toList();
        var level = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayers" -> keepers;
            case "getPlayer" -> keepers.get((short) a[0]);
            case "getLevelData" -> kwd;
            default -> throw new AssertionError(m.getName());
        });
        var settings = Map.of(
                MiscType.DIG_ROCK_HEALTH, setting(MiscType.DIG_ROCK_HEALTH, -20),
                MiscType.MINE_GOLD_HEALTH, setting(MiscType.MINE_GOLD_HEALTH, -20),
                MiscType.GOLD_MINED_FROM_GEMS, setting(MiscType.GOLD_MINED_FROM_GEMS, 9),
                MiscType.MAX_GOLD_PILE_OUTSIDE_TREASURY, setting(MiscType.MAX_GOLD_PILE_OUTSIDE_TREASURY, 3),
                MiscType.WORKER_FULL_GOLD_MARGIN, new MiscVariable(),
                MiscType.CREATURE_CRITICAL_HEALTH_PERCENTAGE_OF_MAX, new MiscVariable(),
                MiscType.GAMBLING_MODIFY_CREATURE_MONEY_MONEY_PER_SECOND, new MiscVariable());
        var data = new DefaultEntityData();
        double[] time = {0};
        IGameTimer timer = () -> time[0];
        MapController[] mapRef = new MapController[1];
        var world = proxy(IGameWorldController.class, (p, m, a) -> switch (m.getName()) {
            case "getMapController" -> mapRef[0];
            case "addListener" -> null;
            default -> throw new AssertionError(m.getName());
        });
        var game = proxy(IGameController.class, (p, m, a) -> switch (m.getName()) {
            case "getGameWorldController" -> world;
            default -> throw new AssertionError(m.getName());
        });
        var objects = new ObjectsController(kwd, data, settings, timer, game, level);
        var events = proxy(GameEventService.class, (p, m, a) -> null);
        var map = mapRef[0] = new MapController(kwd, objects, settings, timer, data, level, events);
        var creatures = new CreaturesController(kwd, data, settings, timer, game, map, level);
        // No doors in the scene. PositionSystem keeps its wrappers in a map keyed by class, so a null
        // wrapper can come first on another JVM and fail getEntityController
        var noDoors = proxy(IDoorsController.class, (p, m, a) -> switch (m.getName()) {
            case "isValidEntity" -> false;
            default -> throw new AssertionError(m.getName());
        });
        var positions = new PositionSystem(map, data, creatures, noDoors, objects);
        var navigation = new NavigationService(map, positions);
        var tasks = new TaskManager(data, world, taskMap.apply(map), objects, creatures, navigation, players, level, positions, settings);
        var imps = data.findEntities(null, CreatureComponent.class).stream().sorted().map(id ->
                new CreatureController(id, data, definition, navigation, tasks, timer, settings,
                        creatures, positions, map, level, objects, null, events)).toList();
        assertEquals(placements.size(), imps.size());
        return new Scene(map, data, positions, navigation, tasks, imps, time, objects);
    }

    private static String replay(String[] fields) throws Exception {
        var scene = scene(fields[1], fields[2]);
        var map = scene.map;
        var data = scene.data;
        var positions = scene.positions;
        var navigation = scene.navigation;
        var tasks = scene.tasks;
        var imps = scene.imps;
        var time = scene.time;

        ((Random) Utils.getRandom()).setSeed(14L);
        var movement = new MovementSystem(data, map);
        try {
            var transitions = new ArrayList<String>();
            var watched = List.of(fields[5].split(";")).stream().map(DigWorkParityTest::point).toList();
            String previous = "";
            for (int tick = 1; tick <= Integer.parseInt(fields[4]); tick++) {
                time[0] = (double) tick / HZ;
                for (String spec : fields[3].split(";")) {
                    var order = ORDER.matcher(spec);
                    if (!order.matches()) throw new IllegalArgumentException(spec);
                    if (Integer.parseInt(order.group(1)) == tick) {
                        var pos = new Vector2f(Integer.parseInt(order.group(3)), Integer.parseInt(order.group(4)));
                        map.selectTiles(pos, pos, order.group(2).equals("+"), OWNER);
                    }
                }
                positions.processTick(1f / HZ);
                navigation.processTick(1f / HZ);
                imps.forEach(c -> c.processTick(1f / HZ));
                tasks.processUnemployedWorkerQueue();

                var workers = imps.stream().map(c -> {
                    var task = c.getAssignedTask();
                    var nav = data.getComponent(c.getEntityId(), Navigation.class);
                    var component = data.getComponent(c.getEntityId(), TaskComponent.class);
                    if (task != null) assertEquals(TaskType.DIG_TILE, task.getTaskType());
                    String work = task == null ? "-" : point(task.getTaskLocation()) + (component.taskStarted ? "*" : "");
                    return work + (nav == null ? "" : ">" + point(nav.target)) + ":" + c.getGold();
                }).sorted().toList();
                var tiles = watched.stream().map(p -> {
                    var t = map.getMapData().getTile(p);
                    return t.getTerrainId() + ":" + t.getHealth() + ":" + t.getGold() + ":" + (t.isSelected(OWNER) ? 1 : 0);
                }).toList();
                // In this map all non-creature entities with Gold/Position are loose piles.
                var piles = data.findEntities(null, Gold.class, Position.class).stream()
                        .filter(id -> data.getComponent(id, CreatureComponent.class) == null)
                        .map(id -> point(WorldUtils.vectorToPoint(data.getComponent(id, Position.class).position))
                                + ":" + data.getComponent(id, Gold.class).gold).sorted().toList();
                String state = String.join("/", workers) + " " + String.join("/", tiles) + " " + (piles.isEmpty() ? "-" : String.join("/", piles));
                if (!previous.equals(state)) transitions.add(tick + " " + state);
                previous = state;
                for (int step = 0; step < 60 / HZ; step++) movement.processTick(1f / 60);
            }
            return String.join(";", transitions);
        } finally {
            movement.stop();
            tasks.stop();
            positions.stop();
        }
    }

    private static Creature imp() {
        var creature = new Creature();
        creature.setCreatureId((short) 1);
        creature.setFlags(EnumSet.of(Creature.CreatureFlag.IS_WORKER));
        creature.setFightStyle(Creature.FightStyle.NON_FIGHTER);
        creature.setMeleeAttackType(Creature.AttackType.NONE);
        creature.setSpells(List.of());
        creature.getAttributes().setHp(100);
        creature.getAttributes().setSpeed(2f);
        creature.getAttributes().setMaxGoldHeld(12);
        var art = new ArtResource();
        art.setFlags(EnumSet.of(ArtResource.ArtResourceFlag.HAS_START_ANIMATION, ArtResource.ArtResourceFlag.HAS_END_ANIMATION));
        art.setData(ArtResource.KEY_FRAMES, 15);
        art.setData(ArtResource.KEY_FPS, 20);
        art.setData(ArtResource.KEY_START_AF, 5);
        art.setData(ArtResource.KEY_END_AF, 5);
        creature.setAnimation(Creature.AnimationType.MELEE_ATTACK, art);
        return creature;
    }

    private static GameMap map(String spec) {
        var rows = spec.split("/");
        var map = new GameMap(rows[0].length(), rows.length);
        for (int y = 0; y < rows.length; y++) {
            for (int x = 0; x < rows[y].length(); x++) {
                var tile = new Tile();
                tile.setTerrainId((short) ("#.dgG".indexOf(rows[y].charAt(x)) + 1));
                tile.setPlayerId(Player.NEUTRAL_PLAYER_ID);
                map.setTile(x, y, tile);
            }
        }
        return map;
    }

    private static Terrain terrain(int id, int health, int gold, TerrainFlag... flags) {
        var terrain = TileSelectionParityTest.terrain(id, flags);
        terrain.setStartingHealth(health);
        terrain.setMaxHealth(health);
        terrain.setGoldValue(gold);
        terrain.setDestroyedTypeTerrainId((short) 2);
        terrain.setMaxHealthTypeTerrainId((short) id);
        return terrain;
    }

    private static MiscVariable setting(MiscType type, int value) {
        var variable = new MiscVariable();
        variable.setVariableId(type);
        variable.setValue(value);
        return variable;
    }

    private static String point(Point p) {
        return p.x + "," + p.y;
    }

    private static Point point(String spec) {
        var xy = spec.split(",");
        return new Point(Integer.parseInt(xy[0]), Integer.parseInt(xy[1]));
    }
}
