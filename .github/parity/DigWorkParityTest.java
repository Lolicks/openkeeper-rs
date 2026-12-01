package toniarts.openkeeper.tools.convert.map;

import com.jme3.math.Vector2f;
import com.simsilica.es.base.DefaultEntityData;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.regex.Pattern;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.component.CreatureComponent;
import toniarts.openkeeper.game.component.Gold;
import toniarts.openkeeper.game.component.Navigation;
import toniarts.openkeeper.game.component.Position;
import toniarts.openkeeper.game.component.TaskComponent;
import toniarts.openkeeper.game.controller.CreaturesController;
import toniarts.openkeeper.game.controller.GameWorldController;
import toniarts.openkeeper.game.controller.IGameController;
import toniarts.openkeeper.game.controller.IGameTimer;
import toniarts.openkeeper.game.controller.IGameWorldController;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.controller.IPlayerController;
import toniarts.openkeeper.game.controller.MapController;
import toniarts.openkeeper.game.controller.ObjectsController;
import toniarts.openkeeper.game.controller.creature.CreatureController;
import toniarts.openkeeper.game.controller.player.PlayerGoldControl;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.event.GameEventService;
import toniarts.openkeeper.game.logic.MovementSystem;
import toniarts.openkeeper.game.logic.PositionSystem;
import toniarts.openkeeper.game.navigation.INavigationService;
import toniarts.openkeeper.game.navigation.NavigationService;
import toniarts.openkeeper.game.task.TaskManager;
import toniarts.openkeeper.game.task.TaskType;
import toniarts.openkeeper.game.task.AbstractTask;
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

    private static String replay(String[] fields) throws Exception {
        var gameMap = map(fields[1]);
        var terrains = Map.of(
                (short) 1, terrain(1, 20, 0, TerrainFlag.SOLID, TerrainFlag.IMPENETRABLE),
                (short) 2, terrain(2, 20, 0),
                (short) 3, terrain(3, 9, 0, TerrainFlag.SOLID, TerrainFlag.TAGGABLE),
                (short) 4, terrain(4, 10, 21, TerrainFlag.SOLID, TerrainFlag.TAGGABLE),
                (short) 5, terrain(5, 10, 1, TerrainFlag.SOLID, TerrainFlag.TAGGABLE, TerrainFlag.IMPENETRABLE));
        var definition = imp();
        var placements = new ArrayList<Thing.KeeperCreature>();
        for (var spec : fields[2].split(";")) {
            var start = spec.split(",");
            var placement = new Thing.KeeperCreature();
            placement.setPosX(Integer.parseInt(start[0]));
            placement.setPosY(Integer.parseInt(start[1]));
            placement.setGoldHeld(Integer.parseInt(start[2]));
            placement.setCreatureId(definition.getId());
            placement.setPlayerId(OWNER);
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
            case "getObject" -> gold;
            default -> throw new AssertionError(m.getName());
        });

        var keeper = new Keeper(false, OWNER);
        var wallet = new PlayerGoldControl(keeper); // No rooms or spare storage.
        var player = proxy(IPlayerController.class, (p, m, a) -> switch (m.getName()) {
            case "getKeeper" -> keeper;
            case "getGoldControl" -> wallet;
            default -> throw new AssertionError(m.getName());
        });
        var level = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayers" -> Map.of(OWNER, keeper);
            case "getPlayer" -> (short) a[0] == OWNER ? keeper : null;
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
        var positions = new PositionSystem(map, data, creatures, null, objects);
        var navigation = new NavigationService(map, positions);
        // Standing idle is deliberate in this fixture. All routes to work use NavigationService.
        var noWander = proxy(INavigationService.class, (p, m, a) ->
                m.getName().equals("findRandomAccessibleTile") ? null : m.invoke(navigation, a));
        var tasks = new TaskManager(data, world, map, objects, creatures, navigation, List.of(player), level, positions, settings);
        var imps = data.findEntities(null, CreatureComponent.class).stream().sorted().map(id ->
                new CreatureController(id, data, definition, noWander, tasks, timer, settings,
                        creatures, positions, map, level, objects, null, events)).toList();
        assertEquals(placements.size(), imps.size());

        ((Random) Utils.getRandom()).setSeed(14L);
        var movement = new MovementSystem(data, map);
        var swingEnd = AbstractTask.class.getDeclaredMethod("getExecutionDuration", toniarts.openkeeper.game.controller.creature.ICreatureController.class);
        swingEnd.setAccessible(true);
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
                boolean trace = fields[0].equals("finite_gold") || fields[0].equals("gems_overflow") || fields[0].equals("pickup_next_tick");
                final int currentTick = tick;
                final String scenario = fields[0];
                if (trace) imps.forEach(c -> debug(scenario, currentTick, "pre", c, data, positions, swingEnd));
                positions.processTick(1f / HZ);
                navigation.processTick(1f / HZ);
                imps.forEach(c -> c.processTick(1f / HZ));
                if (trace) imps.forEach(c -> debug(scenario, currentTick, "logic", c, data, positions, swingEnd));
                tasks.processUnemployedWorkerQueue();

                if (trace) imps.forEach(c -> debug(scenario, currentTick, "post", c, data, positions, swingEnd));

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

    private static void debug(String scenario, int tick, String when,
            toniarts.openkeeper.game.controller.creature.ICreatureController c, DefaultEntityData data,
            PositionSystem positions, java.lang.reflect.Method swingEnd) {
        try {
            var task = c.getAssignedTask();
            var component = data.getComponent(c.getEntityId(), TaskComponent.class);
            var pile = GameWorldController.findLooseGoldPile(data, positions, c.getCreatureCoordinates());
            var position = data.getComponent(c.getEntityId(), Position.class);
            var workSpot = task == null ? "-" : String.valueOf(invokeBoolean(task, "hasWorkSpot"));
            var fullPile = task == null ? "-" : String.valueOf(invokeFullPile(task, c.getCreatureCoordinates()));
            System.out.println("dig-debug " + scenario + " tick=" + tick + " " + when + " worker=" + c.getEntityId()
                    + " state=" + c.getStateMachine().getCurrentState()
                    + " task=" + (task == null ? "-" : task.getId())
                    + " started=" + (component == null ? "-" : component.taskStarted)
                    + " duration=" + (component == null ? "-" : component.taskDuration)
                    + " end=" + (task == null ? "-" : swingEnd.invoke(task, c))
                    + " gold=" + c.getGold()
                    + " valid=" + c.isAssignedTaskValid()
                    + " workSpot=" + workSpot
                    + " fullPileHere=" + fullPile
                    + " atTarget=" + c.isAtAssignedTaskTarget()
                    + " stopped=" + c.isStopped()
                    + " tile=" + c.getCreatureCoordinates()
                    + " pos=" + (position == null ? "-" : position.position)
                    + " pile=" + (pile == null ? "-" : data.getComponent(pile, Gold.class).gold));
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    private static Boolean invokeBoolean(Object task, String name) {
        try {
            var method = task.getClass().getDeclaredMethod(name);
            method.setAccessible(true);
            return (Boolean) method.invoke(task);
        } catch (ReflectiveOperationException e) {
            return null;
        }
    }

    private static Boolean invokeFullPile(Object task, Point p) {
        try {
            var method = task.getClass().getDeclaredMethod("isFullGoldPile", Point.class);
            method.setAccessible(true);
            return (Boolean) method.invoke(task, p);
        } catch (ReflectiveOperationException e) {
            return null;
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
