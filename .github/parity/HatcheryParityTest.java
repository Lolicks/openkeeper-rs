package toniarts.openkeeper.tools.convert.map;

import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Random;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.common.RoomInstance;
import toniarts.openkeeper.game.component.ChickenAi;
import toniarts.openkeeper.game.component.CreatureComponent;
import toniarts.openkeeper.game.component.CreatureHunger;
import toniarts.openkeeper.game.component.CreatureMood;
import toniarts.openkeeper.game.component.Health;
import toniarts.openkeeper.game.component.TaskComponent;
import toniarts.openkeeper.game.component.Decay;
import toniarts.openkeeper.game.component.Navigation;
import toniarts.openkeeper.game.component.ObjectComponent;
import toniarts.openkeeper.game.component.Position;
import toniarts.openkeeper.game.component.Stored;
import toniarts.openkeeper.game.controller.CreaturesController;
import toniarts.openkeeper.game.controller.IDoorsController;
import toniarts.openkeeper.game.controller.IGameController;
import toniarts.openkeeper.game.controller.IGameTimer;
import toniarts.openkeeper.game.controller.IGameWorldController;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.controller.ObjectsController;
import toniarts.openkeeper.game.controller.creature.CreatureController;
import toniarts.openkeeper.game.controller.room.AbstractRoomController.ObjectType;
import toniarts.openkeeper.game.controller.room.HatcheryController;
import toniarts.openkeeper.game.event.GameEventService;
import toniarts.openkeeper.game.logic.ChickenAiSystem;
import toniarts.openkeeper.game.logic.ChickenSpawnSystem;
import toniarts.openkeeper.game.logic.CreatureMoodSystem;
import toniarts.openkeeper.game.logic.CreatureSleepSystem;
import toniarts.openkeeper.game.logic.HealthSystem;
import toniarts.openkeeper.game.logic.MovementSystem;
import toniarts.openkeeper.game.logic.PositionSystem;
import toniarts.openkeeper.game.map.IMapDataInformation;
import toniarts.openkeeper.game.map.IMapTileController;
import toniarts.openkeeper.game.navigation.NavigationService;
import toniarts.openkeeper.game.task.TaskManager;
import toniarts.openkeeper.utils.Point;
import toniarts.openkeeper.utils.Utils;
import toniarts.openkeeper.utils.WorldUtils;

import static org.junit.jupiter.api.Assertions.assertEquals;

/**
 * Tick the original hatchery, chicken spawning and chicken AI on a synthetic level with real DK II values.
 * Optional 8th field: hunger fill,hunger rate,eating frames at 25 fps[,health from a chicken,initial health %], then the
 * keeper's creatures x,z, which eat the chickens. With the health extras HealthSystem ticks too and the creatures show hp.
 * Optional 9th field: anger no food. The creatures then sleep (time sleep 1, they never tire), CreatureSleepSystem and
 * CreatureMoodSystem tick and the creatures show :m<the CreatureMood counters>.
 */
class HatcheryParityTest {
    private static final short OWNER = 3;
    private static final int WIDTH = 9, HEIGHT = 8, TICKS_PER_SEC = 30;

    @Test
    void matchesHatcheryChickens() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_HATCHERY_TRACE")))) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|");
            String actual = replay(fields);
            if (!actual.equals(fields[6])) differences.add(fields[0] + " | " + actual);
        }
        assertEquals(List.of(), differences, "Hatchery trace mismatches (Java transitions)");
    }

    private static ArtResource animation(int frames) {
        var art = new ArtResource();
        art.setData(ArtResource.KEY_FRAMES, frames);
        art.setData(ArtResource.KEY_FPS, 30);
        return art;
    }

    private static String replay(String[] fields) {
        var data = new DefaultEntityData();
        double[] time = {0};
        IGameTimer timer = () -> time[0];
        String[] rect = fields[2].split(",");
        int x0 = Integer.parseInt(rect[0]), y0 = Integer.parseInt(rect[1]);
        int w = Integer.parseInt(rect[2]), h = Integer.parseInt(rect[3]);
        String[] values = fields[3].split(",");
        int ticks = Integer.parseInt(fields[4]);
        boolean ai = fields[5].contains("ai");

        // The hatchery as in Rooms.kwd: coops (35), no SPECIAL_TILES
        var hatchery = new Room();
        hatchery.setRoomId((short) 4);
        hatchery.setFlags(EnumSet.of(Room.RoomFlag.PLACEABLE_ON_LAND, Room.RoomFlag.HAS_WALLS, Room.RoomFlag.BUILDABLE,
                Room.RoomFlag.SPECIAL_WALLS, Room.RoomFlag.HAS_FLAME));
        hatchery.setObjects(List.of((short) 35, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0));
        var levelData = new GameLevel();
        levelData.setTicksPerSec(TICKS_PER_SEC);

        // Chicken and egg as in Objects.kwd
        var chicken = LibraryResearchParityTest.definition(9, GameObject.ObjectFlag.OBJECT_TYPE_FOOD,
                GameObject.ObjectFlag.DIE_OVER_TIME_IF_NOT_IN_ROOM, GameObject.ObjectFlag.CAN_BE_PICKED_UP,
                GameObject.ObjectFlag.CAN_BE_SLAPPED, GameObject.ObjectFlag.DAMAGEABLE);
        chicken.setHp(1000);
        chicken.setSpeed(0.25f);
        chicken.setMeshResource(animation(12));
        chicken.setAdditionalResources(List.of(animation(45), animation(11), animation(1)));
        var egg = LibraryResearchParityTest.definition(47, GameObject.ObjectFlag.DIE_OVER_TIME_IF_NOT_IN_ROOM,
                GameObject.ObjectFlag.CAN_BE_SLAPPED, GameObject.ObjectFlag.DIE_WHEN_SLAPPED, GameObject.ObjectFlag.BOUNCE,
                GameObject.ObjectFlag.BOULDER_CAN_ROLL_THROUGH);
        egg.setHp(128);
        egg.setSpeed(0.25f);
        egg.setMeshResource(animation(45));
        egg.setAdditionalResources(List.of(animation(16)));
        var definitions = new HashMap<Integer, GameObject>();
        definitions.put(9, chicken);
        definitions.put(47, egg);

        // Hungry creatures as in ResearchWorkParityTest: they like research, but there is no library
        var creature = creature(fields.length > 7 ? fields[7] : null);
        String[] need = fields.length > 7 ? fields[7].split(";")[0].split(",") : new String[0];
        boolean healthy = need.length > 3;
        boolean moody = fields.length > 8;
        if (moody) {
            creature.getAttributes().setAngerNoFood(Short.parseShort(fields[8]));
            // CreatureMoodSystem only sees the creatures that sleep
            creature.getAttributes().setTimeSleep(1);
            creature.getAttributes().setTimeAwake(100000);
        }
        var placements = new ArrayList<Thing.KeeperCreature>();
        if (fields.length > 7) {
            var specs = fields[7].split(";");
            for (int i = 1; i < specs.length; i++) {
                String[] pos = specs[i].split(",");
                var placement = new Thing.KeeperCreature();
                placement.setCreatureId(creature.getId());
                placement.setPosX(Integer.parseInt(pos[0]));
                placement.setPosY(Integer.parseInt(pos[1]));
                placement.setPlayerId(OWNER);
                placement.setLevel((short) 1);
                placement.setInitialHealth(healthy ? Integer.parseInt(need[4]) : 100);
                placement.setFlags(EnumSet.of(Thing.Creature.CreatureFlag.WILL_FIGHT));
                placements.add(placement);
            }
        }
        var settings = new HashMap<Variable.MiscVariable.MiscType, Variable.MiscVariable>();
        for (var type : List.of(Variable.MiscVariable.MiscType.CREATURE_CRITICAL_HEALTH_PERCENTAGE_OF_MAX,
                Variable.MiscVariable.MiscType.GAMBLING_MODIFY_CREATURE_MONEY_MONEY_PER_SECOND,
                Variable.MiscVariable.MiscType.WORKER_FULL_GOLD_MARGIN,
                Variable.MiscVariable.MiscType.MAX_GOLD_PILE_OUTSIDE_TREASURY,
                Variable.MiscVariable.MiscType.CREATURE_SLEEPS_WHEN_BELOW_PERCENT_HEALTH,
                Variable.MiscVariable.MiscType.CANNOT_SLEEP_MODIFY_CREATURE_HEALTH_PER_SECOND,
                Variable.MiscVariable.MiscType.MODIFY_ANGER_OF_CREATURE_IN_LAIR_PER_SECOND)) {
            settings.put(type, misc(type, 0));
        }
        settings.put(Variable.MiscVariable.MiscType.CHICKEN_GENERATION_TIME_PER_HATCHERY, misc(
                Variable.MiscVariable.MiscType.CHICKEN_GENERATION_TIME_PER_HATCHERY, Integer.parseInt(values[0])));
        settings.put(Variable.MiscVariable.MiscType.MAX_FREE_RANGE_CHICKENS_PER_PLAYER, misc(
                Variable.MiscVariable.MiscType.MAX_FREE_RANGE_CHICKENS_PER_PLAYER, Integer.parseInt(values[1])));

        if (healthy) {
            // HealthSystem: no lair, no deaths within the scene
            settings.put(Variable.MiscVariable.MiscType.CREATURE_DYING_STATE_DURATION_SECONDS, misc(
                    Variable.MiscVariable.MiscType.CREATURE_DYING_STATE_DURATION_SECONDS, 1000));
            settings.put(Variable.MiscVariable.MiscType.PRISON_MODIFY_CREATURE_HEALTH_PER_SECOND, misc(
                    Variable.MiscVariable.MiscType.PRISON_MODIFY_CREATURE_HEALTH_PER_SECOND, 0));
            settings.put(Variable.MiscVariable.MiscType.MODIFY_HEALTH_OF_CREATURE_IN_LAIR_PER_SECOND, misc(
                    Variable.MiscVariable.MiscType.MODIFY_HEALTH_OF_CREATURE_IN_LAIR_PER_SECOND, 0));
        }

        var kwd = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getObject" -> definitions.computeIfAbsent((int) a[0], id -> LibraryResearchParityTest.definition(id));
            case "getGameLevel" -> levelData;
            case "getCreature" -> creature;
            case "getImp" -> new Creature();
            case "getCreatureStats" -> null;
            case "getThings" -> a != null && a[0] == Thing.KeeperCreature.class ? placements : List.of();
            case "getResearchOrder" -> List.of();
            case "getVariables" -> settings;
            case "getRoomById" -> (int) a[0] == 4 ? hatchery : null;
            default -> throw new AssertionError(m.getName());
        });
        var spell = new KeeperSpell();
        spell.setKeeperSpellId((short) 8);
        var player = LibraryResearchParityTest.keeper(OWNER, kwd, spell, hatchery);
        var level = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayer" -> (short) a[0] == OWNER || (short) a[0] == Player.NEUTRAL_PLAYER_ID ? player.getKeeper() : null;
            case "getLevelData" -> kwd;
            default -> throw new AssertionError(m.getName());
        });
        IMapController[] mapRef = new IMapController[1];
        NavigationService[] navigationRef = new NavigationService[1];
        var world = proxy(IGameWorldController.class, (p, m, a) -> switch (m.getName()) {
            case "getMapController" -> mapRef[0];
            case "addListener" -> null;
            default -> throw new AssertionError(m.getName());
        });
        var game = proxy(IGameController.class, (p, m, a) -> switch (m.getName()) {
            case "getGameWorldController" -> world;
            case "getNavigationService" -> navigationRef[0];
            default -> throw new AssertionError(m.getName());
        });
        var objects = new ObjectsController(kwd, data, settings, timer, game, level);
        var instance = new RoomInstance(hatchery);
        instance.setOwnerId(OWNER);
        for (int x = x0; x < x0 + w; x++) {
            for (int y = y0; y < y0 + h; y++) instance.addCoordinate(new Point(x, y));
        }
        instance.setWallSections(List.of());
        var room = new HatcheryController(data.createEntity(), data, kwd, instance, objects, timer);
        room.construct();
        player.getRoomControl().init(List.of(room));

        var map = mapRef[0] = map(room);
        var creatures = new CreaturesController(kwd, data, settings, timer, game, map, level);
        // No doors in the scene. PositionSystem keeps its wrappers in a map keyed by class, so a null
        // wrapper can come first on another JVM and fail getEntityController
        var noDoors = proxy(IDoorsController.class, (p, m, a) -> switch (m.getName()) {
            case "isValidEntity" -> false;
            default -> throw new AssertionError(m.getName());
        });
        var lookup = new PositionSystem(map, data, creatures, noDoors, objects);
        var navigation = navigationRef[0] = new NavigationService(map, lookup);
        var tasks = new TaskManager(data, world, map, objects, creatures, navigation, List.of(player), level, lookup, settings);
        var keepers = data.findEntities(null, CreatureComponent.class).stream().sorted()
                .map(id -> new CreatureController(id, data, creature, navigation, tasks, timer, settings,
                        creatures, lookup, map, level, objects, null, null)).toList();
        assertEquals(placements.size(), keepers.size());

        var events = new ArrayList<String>();
        events.add("coops=" + String.join("/", room.getFloorFurniture().stream().sorted()
                .map(id -> point(WorldUtils.vectorToPoint(data.getComponent(id, Position.class).position))).toList())
                + " max=" + room.getMaxCapacity());
        ((Random) Utils.getRandom()).setSeed(Long.parseLong(fields[1]));
        var spawn = new ChickenSpawnSystem(data, objects, List.of(player), settings, map);
        var chickens = ai ? new ChickenAiSystem(data, objects) : null;
        var movement = new MovementSystem(data, map);
        var healthSystem = healthy ? new HealthSystem(data, lookup, settings, creatures, level, List.of(player), map, timer,
                proxy(GameEventService.class, (p, m, a) -> switch (m.getName()) {
                    case "emit" -> null;
                    default -> throw new AssertionError(m.getName());
                })) : null;
        var sleep = moody ? new CreatureSleepSystem(data, kwd, timer) : null;
        var moodSystem = moody ? new CreatureMoodSystem(data, kwd, List.of(player), timer, settings) : null;
        // Changes only: the hatchery, then each bird by the order it was first seen
        String previous = "";
        var ordinals = new HashMap<com.simsilica.es.EntityId, Integer>();
        var descriptions = new HashMap<com.simsilica.es.EntityId, String>();
        var creatureDescriptions = new HashMap<Integer, String>();
        for (int tick = 1; tick <= ticks; tick++) {
            time[0] = (double) tick / TICKS_PER_SEC;
            lookup.processTick(1f / TICKS_PER_SEC);
            navigation.processTick(0);
            // GameLoopManager: CreatureSleepSystem, CreatureMoodSystem, then HealthSystem before ChickenSpawnSystem,
            // the creatures and the chickens
            if (sleep != null) sleep.processTick(1f / TICKS_PER_SEC);
            if (moodSystem != null) moodSystem.processTick(1f / TICKS_PER_SEC);
            if (healthSystem != null) healthSystem.processTick(1f / TICKS_PER_SEC);
            spawn.processTick(1f / TICKS_PER_SEC);
            keepers.forEach(c -> c.processTick(1f / TICKS_PER_SEC));
            if (chickens != null) chickens.processTick(1f / TICKS_PER_SEC);
            String state = "cap=" + room.getUsedCapacity() + " last=" + String.format(Locale.ROOT, "%.8f", room.getLastSpawnTime());
            if (!state.equals(previous)) {
                events.add(tick + " " + state);
                previous = state;
            }
            var alive = birds(data);
            for (var id : alive) {
                ordinals.computeIfAbsent(id, key -> ordinals.size());
                String description = bird(data, id);
                if (!description.equals(descriptions.put(id, description))) {
                    events.add(tick + " #" + ordinals.get(id) + "=" + description);
                }
            }
            for (var id : List.copyOf(descriptions.keySet())) {
                if (!alive.contains(id)) {
                    descriptions.remove(id);
                    events.add(tick + " #" + ordinals.get(id) + "=-");
                }
            }
            for (int i = 0; i < keepers.size(); i++) {
                String description = keeper(data, keepers.get(i), healthy, moody);
                if (!description.equals(creatureDescriptions.put(i, description))) {
                    events.add(tick + " @" + i + "=" + description);
                }
            }
            movement.processTick(1f / 60);
            movement.processTick(1f / 60);
        }
        events.add("end=" + String.join("/", birds(data).stream().map(id -> {
            var position = data.getComponent(id, Position.class);
            return String.format(Locale.ROOT, "%.4f,%.4f", position.position.x, position.position.z);
        }).toList()));
        movement.stop();
        spawn.stop();
        if (chickens != null) chickens.stop();
        if (healthSystem != null) healthSystem.stop();
        if (sleep != null) sleep.stop();
        if (moodSystem != null) moodSystem.stop();
        lookup.stop();
        tasks.stop();
        return String.join(";", events);
    }

    /** Eggs and chickens in the order of creation. */
    private static List<com.simsilica.es.EntityId> birds(DefaultEntityData data) {
        return data.findEntities(null, ObjectComponent.class, Position.class).stream().filter(id -> {
            short objectId = data.getComponent(id, ObjectComponent.class).objectId;
            return objectId == 9 || objectId == 47;
        }).sorted().toList();
    }

    private static String bird(DefaultEntityData data, com.simsilica.es.EntityId id) {
        var kind = data.getComponent(id, ObjectComponent.class).objectId == 9 ? "c" : "e";
        var at = WorldUtils.vectorToPoint(data.getComponent(id, Position.class).position);
        var flags = (data.getComponent(id, Stored.class) != null ? "s" : "") + (data.getComponent(id, Decay.class) != null ? "d" : "");
        var chickenAi = data.getComponent(id, ChickenAi.class);
        var state = chickenAi == null ? "-" : switch (chickenAi.getChickenState()) {
            case HATCHING_START -> "HS";
            case HATCHING_END -> "HE";
            case WANDERING -> "W";
            case PECKING -> "P";
        };
        var nav = data.getComponent(id, Navigation.class);
        // The exact place where a chicken stopped to peck checks the steering
        var exact = state.equals("P")
                ? String.format(Locale.ROOT, "@%.4f,%.4f", data.getComponent(id, Position.class).position.x,
                        data.getComponent(id, Position.class).position.z) : "";
        return kind + point(at) + flags + ":" + state + exact + (nav == null ? "" : ">" + point(nav.target));
    }

    /**
     * Tile, AI state, chickens still needed and the task: eat:<task location>@<work position>><face>:<phase> or
     * ~<wander target>, then hp<health> when the health is traced and :m<general,no food,no lair,no work,no pay,other>
     * of CreatureMood (- without one) when the mood is.
     */
    private static String keeper(DefaultEntityData data, CreatureController c, boolean healthy, boolean moody) {
        var at = point(c.getCreatureCoordinates());
        var hunger = data.getComponent(c.getEntityId(), CreatureHunger.class);
        var nav = data.getComponent(c.getEntityId(), Navigation.class);
        var task = c.getAssignedTask();
        String job;
        if (task == null) {
            job = nav == null ? "-" : "~" + point(nav.target);
        } else {
            var state = data.getComponent(c.getEntityId(), TaskComponent.class);
            var location = task.getTaskLocation();
            job = task.getTaskType() + ":" + (location == null ? "-" : point(location));
            if (state.taskStarted || nav != null) {
                var exact = task.getWorkPosition(c);
                job += (exact == null ? "@-" : String.format(Locale.ROOT, "@%.4f,%.4f", exact.x, exact.y))
                        + ":" + (state.taskStarted ? "work" : "walk");
            }
        }
        var health = data.getComponent(c.getEntityId(), Health.class);
        return at + ":" + c.getStateMachine().getCurrentState() + ":" + (hunger == null ? "-" : hunger.amountNeeded) + ":" + job
                + (healthy ? ":hp" + (health == null ? "-" : health.health) : "") + (moody ? mood(data, c) : "");
    }

    private static String mood(DefaultEntityData data, CreatureController c) {
        var mood = data.getComponent(c.getEntityId(), CreatureMood.class);
        return ":m" + (mood == null ? "-" : mood.general + "," + mood.noFood + "," + mood.noLair + "," + mood.noWork + ","
                + mood.noPay + "," + mood.other);
    }

    private static Creature creature(String spec) {
        var creature = new Creature();
        creature.setCreatureId((short) 1);
        creature.setFlags(EnumSet.of(Creature.CreatureFlag.NOT_TRAIN_WHEN_IDLE));
        creature.setFightStyle(Creature.FightStyle.NON_FIGHTER);
        creature.setMeleeAttackType(Creature.AttackType.NONE);
        creature.setSpells(List.of());
        var pref = new Creature.JobPreference();
        pref.setJobType(Creature.JobType.RESEARCH);
        pref.setChance((short) 100);
        creature.setHappyJobs(new Creature.JobPreference[]{pref});
        var attr = creature.getAttributes();
        attr.setWidth(0.75f);
        attr.setHp(100);
        attr.setSpeed(2f);
        attr.setResearchPerSecond(80);
        if (spec != null) {
            String[] need = spec.split(";")[0].split(",");
            attr.setHungerFill(Short.parseShort(need[0]));
            attr.setHungerRate(Float.parseFloat(need[1]));
            var art = new ArtResource();
            art.setData(ArtResource.KEY_FRAMES, Integer.parseInt(need[2]));
            art.setData(ArtResource.KEY_FPS, 25);
            creature.setAnimation(Creature.AnimationType.EATING, art);
            if (need.length > 3) attr.setHpFromChicken(Integer.parseInt(need[3]));
        }
        return creature;
    }

    private static Variable.MiscVariable misc(Variable.MiscVariable.MiscType type, int value) {
        var variable = new Variable.MiscVariable();
        variable.setVariableId(type);
        variable.setValue(value);
        return variable;
    }

    private static String point(Point p) {
        return p.x + "," + p.y;
    }

    private static IMapController map(HatcheryController room) {
        var land = new Terrain();
        land.setFlags(EnumSet.of(Terrain.TerrainFlag.OWNABLE));
        var solid = new Terrain();
        solid.setFlags(EnumSet.of(Terrain.TerrainFlag.SOLID));
        var floor = new Terrain();
        floor.setFlags(EnumSet.of(Terrain.TerrainFlag.ROOM, Terrain.TerrainFlag.OWNABLE));
        var tiles = new IMapTileController[HEIGHT][WIDTH];
        for (int y = 0; y < HEIGHT; y++) {
            for (int x = 0; x < WIDTH; x++) {
                var at = new Point(x, y);
                tiles[y][x] = proxy(IMapTileController.class, (p, m, a) -> switch (m.getName()) {
                    case "getLocation" -> at;
                    case "getIndex" -> at.y * WIDTH + at.x;
                    case "getX" -> at.x;
                    case "getY" -> at.y;
                    case "getOwnerId" -> OWNER;
                    default -> throw new AssertionError(m.getName());
                });
            }
        }
        var tileData = proxy(IMapDataInformation.class, (p, m, a) -> switch (m.getName()) {
            case "getWidth" -> WIDTH;
            case "getHeight" -> HEIGHT;
            case "getTile" -> {
                var at = a.length == 1 ? (Point) a[0] : new Point((int) a[0], (int) a[1]);
                yield at.x >= 0 && at.x < WIDTH && at.y >= 0 && at.y < HEIGHT ? tiles[at.y][at.x] : null;
            }
            default -> throw new AssertionError(m.getName());
        });
        return proxy(IMapController.class, (p, m, a) -> switch (m.getName()) {
            case "getMapData" -> tileData;
            case "getTerrain" -> {
                var at = ((IMapTileController) a[0]).getLocation();
                // The map edge is rock, as in the real levels
                boolean edge = at.x == 0 || at.y == 0 || at.x == WIDTH - 1 || at.y == HEIGHT - 1;
                yield room.getRoomInstance().hasCoordinate(at) ? floor : edge ? solid : land;
            }
            case "getRoomControllerByCoordinates" -> room.getRoomInstance().hasCoordinate((Point) a[0]) ? room : null;
            case "getRoomController" -> room.getEntityId().equals(a[0]) ? room : null;
            case "getRoomsByFunction" -> a[0] == ObjectType.FOOD && (short) a[1] == OWNER ? List.of(room) : List.of();
            case "isWater", "isLava", "isSelected", "isClaimableWall", "isClaimableTile", "isRepairableWall", "isClaimableRoom" -> false;
            case "addListener" -> null;
            default -> throw new AssertionError(m.getName());
        });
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
