package toniarts.openkeeper.tools.convert.map;

import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Random;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.common.RoomInstance;
import toniarts.openkeeper.game.component.CreatureComponent;
import toniarts.openkeeper.game.component.CreatureHunger;
import toniarts.openkeeper.game.component.Food;
import toniarts.openkeeper.game.component.Gold;
import toniarts.openkeeper.game.component.Position;
import toniarts.openkeeper.game.component.Navigation;
import toniarts.openkeeper.game.component.Owner;
import toniarts.openkeeper.game.component.TaskComponent;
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
import toniarts.openkeeper.game.controller.room.LibraryController;
import toniarts.openkeeper.game.logic.PositionSystem;
import toniarts.openkeeper.game.logic.MovementSystem;
import toniarts.openkeeper.game.logic.PlayerSpellbookSystem;
import toniarts.openkeeper.game.map.IMapDataInformation;
import toniarts.openkeeper.game.map.IMapTileController;
import toniarts.openkeeper.game.map.WallSection;
import toniarts.openkeeper.game.map.WallSection.WallDirection;
import toniarts.openkeeper.game.navigation.NavigationService;
import toniarts.openkeeper.game.task.TaskManager;
import toniarts.openkeeper.game.task.TaskType;
import toniarts.openkeeper.utils.Point;
import toniarts.openkeeper.utils.Utils;
import toniarts.openkeeper.utils.WorldUtils;

import static org.junit.jupiter.api.Assertions.assertEquals;

/** Tick original job selection, walking, and research using synthetic KWD records. */
class ResearchWorkParityTest {
    private static final short OWNER = 3;
    private static final int WIDTH = 7, HEIGHT = 6, TICKS_PER_SEC = 30;

    @Test
    void matchesAssignedResearchWork() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_RESEARCH_WORK_TRACE")))) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|");
            String actual = replay(fields);
            if (!actual.equals(fields[6])) differences.add(fields[0] + " | " + actual);
        }
        assertEquals(List.of(), differences, "Assigned research trace mismatches (Java transitions)");
    }

    private static String replay(String[] fields) {
        boolean wall = fields[2].equals("wall");
        var data = new DefaultEntityData();
        double[] time = {0};
        IGameTimer timer = () -> time[0];
        var library = new Room();
        library.setRoomId((short) 6);
        library.setFlags(EnumSet.of(Room.RoomFlag.BUILDABLE, Room.RoomFlag.HAS_WALLS,
                Room.RoomFlag.SPECIAL_TILES, Room.RoomFlag.SPECIAL_WALLS));
        library.setObjects(List.of((short) 64, (short) 0, (short) 0, (short) (wall ? 58 : 0),
                (short) 0, (short) 0, (short) 0, (short) 0));
        var spell = new KeeperSpell();
        spell.setKeeperSpellId((short) 8);
        var step = new Variable.ResearchOrder();
        step.setType(Variable.ResearchOrder.ResearchOrderType.SPELL);
        step.setTypeId(8);
        step.setResearchPoints(Integer.parseInt(fields[3]));
        var levelData = new GameLevel();
        levelData.setTicksPerSec(TICKS_PER_SEC);
        var shelf = LibraryResearchParityTest.definition(64);
        shelf.setWidth(0.5f);
        var wallBook = LibraryResearchParityTest.definition(58);
        var book = LibraryResearchParityTest.definition(4, GameObject.ObjectFlag.OBJECT_TYPE_SPELL_BOOK);

        // Optional 8th field: how far the researchers see, so neutral creatures can be sensed
        var creature = definition(Integer.parseInt(fields[4]));
        creature.getAttributes().setDistanceCanSee(fields.length > 7 ? Float.parseFloat(fields[7]) : 0);
        // Optional 9th field: loose gold piles x,z:amount, the researchers then carry up to 100 gold
        var piles = new ArrayList<Thing.Object>();
        boolean hasPiles = fields.length > 8 && !fields[8].isEmpty();
        if (hasPiles) {
            creature.getAttributes().setMaxGoldHeld(100);
            for (String spec : fields[8].split(";")) {
                String[] pile = spec.split("[,:]");
                var object = new Thing.Object();
                object.setObjectId((short) 1);
                object.setPosX(Integer.parseInt(pile[0]));
                object.setPosY(Integer.parseInt(pile[1]));
                object.setMoneyAmount(Integer.parseInt(pile[2]));
                object.setPlayerId(Player.NEUTRAL_PLAYER_ID);
                piles.add(object);
            }
        }
        // Optional 10th field: hunger fill,hunger rate,eating frames at 25 fps, then the keeper's chickens x,z
        boolean hunger = fields.length > 9;
        if (hunger) {
            String[] specs = fields[9].split(";");
            String[] need = specs[0].split(",");
            creature.getAttributes().setHungerFill(Short.parseShort(need[0]));
            creature.getAttributes().setHungerRate(Float.parseFloat(need[1]));
            int frames = Integer.parseInt(need[2]);
            if (frames > 0) {
                var art = new ArtResource();
                art.setData(ArtResource.KEY_FRAMES, frames);
                art.setData(ArtResource.KEY_FPS, 25);
                creature.setAnimation(Creature.AnimationType.EATING, art);
            }
            for (int i = 1; i < specs.length; i++) {
                String[] at = specs[i].split(",");
                var object = new Thing.Object();
                object.setObjectId((short) 9);
                object.setPosX(Integer.parseInt(at[0]));
                object.setPosY(Integer.parseInt(at[1]));
                object.setPlayerId(OWNER);
                piles.add(object);
            }
        }
        var chicken = LibraryResearchParityTest.definition(9, GameObject.ObjectFlag.OBJECT_TYPE_FOOD);
        chicken.setHp(10);
        var gold = LibraryResearchParityTest.definition(1, GameObject.ObjectFlag.OBJECT_TYPE_GOLD);
        var bystander = bystander();
        var placements = new ArrayList<Thing.KeeperCreature>();
        var neutrals = new ArrayList<Thing.NeutralCreature>();
        for (String start : fields[5].split(";")) {
            if (start.startsWith("n")) {
                String[] pos = start.substring(1).split(",");
                var neutral = new Thing.NeutralCreature();
                neutral.setCreatureId(bystander.getId());
                neutral.setPosX(Integer.parseInt(pos[0]));
                neutral.setPosY(Integer.parseInt(pos[1]));
                neutral.setLevel((short) 1);
                neutral.setInitialHealth(100);
                neutral.setFlags(EnumSet.noneOf(Thing.Creature.CreatureFlag.class));
                neutrals.add(neutral);
                continue;
            }
            String[] pos = start.split(",");
            var placement = new Thing.KeeperCreature();
            placement.setCreatureId(creature.getId());
            placement.setPosX(Integer.parseInt(pos[0]));
            placement.setPosY(Integer.parseInt(pos[1]));
            placement.setPlayerId(OWNER);
            placement.setLevel((short) 1);
            placement.setInitialHealth(100);
            placement.setFlags(EnumSet.of(Thing.Creature.CreatureFlag.WILL_FIGHT));
            placements.add(placement);
        }
        var kwd = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getObject" -> switch ((int) a[0]) {
                case 1 -> gold;
                case 4 -> book;
                case 9 -> chicken;
                case 58 -> wallBook;
                case 64 -> shelf;
                default -> LibraryResearchParityTest.definition((int) a[0]); // decorative pillar
            };
            case "getGameLevel" -> levelData;
            case "getCreature" -> (short) a[0] == bystander.getId() ? bystander : creature;
            case "getImp" -> new Creature();
            case "getCreatureStats" -> null;
            case "getThings" -> a != null && a[0] == Thing.KeeperCreature.class ? placements
                    : a != null && a[0] == Thing.NeutralCreature.class ? neutrals
                    : a != null && a[0] == Thing.Object.class ? piles : List.of();
            case "getKeeperSpellById" -> spell;
            case "getResearchOrder" -> List.of(step);
            default -> throw new AssertionError(m.getName());
        });
        var player = LibraryResearchParityTest.keeper(OWNER, kwd, spell, library);
        var level = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayer" -> (short) a[0] == OWNER ? player.getKeeper() : null;
            case "getLevelData" -> kwd;
            default -> throw new AssertionError(m.getName());
        });
        var settings = Map.of(
                Variable.MiscVariable.MiscType.CREATURE_CRITICAL_HEALTH_PERCENTAGE_OF_MAX, new Variable.MiscVariable(),
                Variable.MiscVariable.MiscType.GAMBLING_MODIFY_CREATURE_MONEY_MONEY_PER_SECOND, new Variable.MiscVariable(),
                Variable.MiscVariable.MiscType.WORKER_FULL_GOLD_MARGIN, new Variable.MiscVariable(),
                Variable.MiscVariable.MiscType.MAX_GOLD_PILE_OUTSIDE_TREASURY, new Variable.MiscVariable());
        IMapController[] mapRef = new IMapController[1];
        var world = proxy(IGameWorldController.class, (p, m, a) -> switch (m.getName()) {
            case "getMapController" -> mapRef[0];
            case "addListener" -> null;
            default -> throw new AssertionError(m.getName());
        });
        var game = proxy(IGameController.class, (p, m, a) -> switch (m.getName()) {
            case "getGameWorldController" -> world;
            default -> throw new AssertionError(m.getName());
        });
        // Real levels have a neutral player, so ObjectsController loads neutral things such as gold piles
        var objectLevel = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayer" -> (short) a[0] == OWNER || (short) a[0] == Player.NEUTRAL_PLAYER_ID ? player.getKeeper() : null;
            default -> throw new AssertionError(m.getName());
        });
        var objects = new ObjectsController(kwd, data, settings, timer, game, objectLevel);
        var instance = new RoomInstance(library);
        instance.setOwnerId(OWNER);
        for (int x = 1; x <= 3; x++) {
            for (int y = 1; y <= 3; y++) instance.addCoordinate(new Point(x, y));
        }
        instance.setWallSections(wall ? List.of(new WallSection(WallDirection.SOUTH,
                List.of(new Point(1, 1), new Point(2, 1), new Point(3, 1)))) : List.of());
        var room = new LibraryController(data.createEntity(), data, kwd, instance, objects, timer);
        room.construct();
        player.getRoomControl().init(List.of(room));

        var map = mapRef[0] = map(room, wall);
        var creatures = new CreaturesController(kwd, data, settings, timer, game, map, level);
        // No doors in the scene. PositionSystem keeps its wrappers in a map keyed by class, so a null
        // wrapper can come first on another JVM and fail getEntityController
        var noDoors = proxy(IDoorsController.class, (p, m, a) -> switch (m.getName()) {
            case "isValidEntity" -> false;
            default -> throw new AssertionError(m.getName());
        });
        var lookup = new PositionSystem(map, data, creatures, noDoors, objects);
        var navigation = new NavigationService(map, lookup);
        var tasks = new TaskManager(data, world, map, objects, creatures, navigation, List.of(player), level, lookup, settings);
        var researchers = data.findEntities(null, CreatureComponent.class).stream().sorted()
                .map(id -> new CreatureController(id, data, kwd.getCreature(data.getComponent(id, CreatureComponent.class).creatureId), navigation, tasks, timer, settings,
                        creatures, lookup, map, level, objects, null, null)).toList();
        assertEquals(placements.size() + neutrals.size(), researchers.size());

        var events = new ArrayList<String>();
        events.add("rate=" + researchers.getFirst().getResearchPerTick());
        ((Random) Utils.getRandom()).setSeed(Long.parseLong(fields[1]));
        var books = new PlayerSpellbookSystem(data, kwd, List.of(player));
        var movement = new MovementSystem(data, map);
        String previous = "";
        for (int tick = 1; tick <= 330; tick++) {
            time[0] = (double) tick / TICKS_PER_SEC;
            lookup.processTick(1f / TICKS_PER_SEC);
            navigation.processTick(0);
            books.processTick(0);
            researchers.forEach(c -> c.processTick(1f / TICKS_PER_SEC));
            var assignments = new ArrayList<String>();
            for (var c : researchers) {
                var task = c.getAssignedTask();
                if (task == null) {
                    // Wandering without a task: the path target
                    var nav = data.getComponent(c.getEntityId(), Navigation.class);
                    assignments.add(nav == null ? "-" : "~" + point(nav.target));
                } else {
                    var state = data.getComponent(c.getEntityId(), TaskComponent.class);
                    var nav = data.getComponent(c.getEntityId(), Navigation.class);
                    // A chicken eaten by another creature leaves its GoToEat without a place until the next update
                    var at = task.getTaskLocation();
                    String job = (hunger && task.getTaskType() == TaskType.GO_TO_EAT ? "eat:" : "") + (at == null ? "-" : point(at));
                    if (state.taskStarted || nav != null) {
                        var exact = task.getWorkPosition(c);
                        var face = task.getFaceLocation();
                        job += (exact == null ? "@-" : String.format(Locale.ROOT, "@%.4f,%.4f", exact.x, exact.y))
                                + ">" + (face == null ? "-" : point(face)) + ":" + (state.taskStarted ? "work" : "walk");
                    }
                    assignments.add(job);
                }
            }
            var known = player.getKeeper().getAvailableSpells().getFirst();
            String state = String.join("/", assignments) + " books=" + room.getObjectControl(ObjectType.SPELL_BOOK).getCurrentCapacity()
                    + " spell=" + (known.isUpgraded() ? 2 : known.isDiscovered() ? 1 : 0);
            if (!neutrals.isEmpty()) {
                state += " owners=" + String.join(",", researchers.stream()
                        .map(c -> String.valueOf(data.getComponent(c.getEntityId(), Owner.class).ownerId)).toList());
            }
            if (hasPiles) {
                state += " gold=" + String.join(",", researchers.stream().map(c -> String.valueOf(c.getGold())).toList());
                var loose = data.findEntities(null, Gold.class, Position.class).stream()
                        .filter(id -> data.getComponent(id, CreatureComponent.class) == null)
                        .map(id -> point(WorldUtils.vectorToPoint(data.getComponent(id, Position.class).position))
                                + ":" + data.getComponent(id, Gold.class).gold).sorted().toList();
                state += " piles=" + (loose.isEmpty() ? "-" : String.join("/", loose));
            }
            if (hunger) {
                state += " ai=" + String.join(",", researchers.stream().map(c -> String.valueOf(c.getStateMachine().getCurrentState())).toList());
                state += " hunger=" + String.join(",", researchers.stream().map(c -> {
                    var h = data.getComponent(c.getEntityId(), CreatureHunger.class);
                    return h == null ? "-" : String.valueOf(h.amountNeeded);
                }).toList());
                var food = data.findEntities(null, Food.class, Position.class).stream()
                        .map(id -> point(WorldUtils.vectorToPoint(data.getComponent(id, Position.class).position))).sorted().toList();
                state += " food=" + (food.isEmpty() ? "-" : String.join("/", food));
            }
            if (!state.equals(previous)) {
                var target = player.getKeeper().getCurrentResearch();
                events.add(tick + " " + state + " points=" + (target == null ? "-" : target.getResearch()));
                previous = state;
            }
            movement.processTick(1f / 60);
            movement.processTick(1f / 60);
        }
        movement.stop();
        books.stop();
        lookup.stop();
        tasks.stop();
        return String.join(";", events);
    }

    private static String point(Point p) {
        return p.x + "," + p.y;
    }

    private static Creature definition(int frames) {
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
        if (frames > 0) {
            var art = new ArtResource();
            art.setData(ArtResource.KEY_FRAMES, frames);
            art.setData(ArtResource.KEY_FPS, 25);
            creature.setAnimation(Creature.AnimationType.RESEARCHING, art);
        }
        return creature;
    }

    /** A creature with no jobs, for the neutral creatures a researcher may come across. */
    private static Creature bystander() {
        var creature = new Creature();
        creature.setCreatureId((short) 2);
        creature.setFlags(EnumSet.of(Creature.CreatureFlag.NOT_TRAIN_WHEN_IDLE));
        creature.setFightStyle(Creature.FightStyle.NON_FIGHTER);
        creature.setMeleeAttackType(Creature.AttackType.NONE);
        creature.setSpells(List.of());
        creature.setHappyJobs(new Creature.JobPreference[0]);
        var attr = creature.getAttributes();
        attr.setWidth(0.75f);
        attr.setHp(100);
        attr.setSpeed(2f);
        return creature;
    }

    private static IMapController map(LibraryController room, boolean wall) {
        var land = new Terrain();
        land.setFlags(EnumSet.of(Terrain.TerrainFlag.OWNABLE));
        var solid = new Terrain();
        solid.setFlags(EnumSet.of(Terrain.TerrainFlag.SOLID));
        var library = new Terrain();
        library.setFlags(EnumSet.of(Terrain.TerrainFlag.ROOM, Terrain.TerrainFlag.OWNABLE));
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
                yield room.getRoomInstance().hasCoordinate(at) ? library : edge ? solid : land;
            }
            case "getRoomControllerByCoordinates" -> room.getRoomInstance().hasCoordinate((Point) a[0]) ? room : null;
            case "getRoomsByFunction" -> a[0] == ObjectType.RESEARCHER && (short) a[1] == OWNER ? List.of(room) : List.of();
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
