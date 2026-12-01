package toniarts.openkeeper.tools.convert.map;

import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Random;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.common.RoomInstance;
import toniarts.openkeeper.game.component.CreatureComponent;
import toniarts.openkeeper.game.component.CreatureMood;
import toniarts.openkeeper.game.component.CreaturePay;
import toniarts.openkeeper.game.component.Gold;
import toniarts.openkeeper.game.component.Navigation;
import toniarts.openkeeper.game.component.ObjectComponent;
import toniarts.openkeeper.game.component.Position;
import toniarts.openkeeper.game.component.TaskComponent;
import toniarts.openkeeper.game.controller.CreaturesController;
import toniarts.openkeeper.game.controller.GameWorldController;
import toniarts.openkeeper.game.controller.IDoorsController;
import toniarts.openkeeper.game.controller.IGameController;
import toniarts.openkeeper.game.controller.IGameTimer;
import toniarts.openkeeper.game.controller.IGameWorldController;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.controller.IPlayerController;
import toniarts.openkeeper.game.controller.ObjectsController;
import toniarts.openkeeper.game.controller.creature.CreatureController;
import toniarts.openkeeper.game.controller.player.PlayerGoldControl;
import toniarts.openkeeper.game.controller.player.PlayerResearchControl;
import toniarts.openkeeper.game.controller.player.PlayerRoomControl;
import toniarts.openkeeper.game.controller.player.PlayerSpellControl;
import toniarts.openkeeper.game.controller.player.PlayerStatsControl;
import toniarts.openkeeper.game.controller.room.AbstractRoomController.ObjectType;
import toniarts.openkeeper.game.controller.room.IRoomController;
import toniarts.openkeeper.game.controller.room.LibraryController;
import toniarts.openkeeper.game.controller.room.TreasuryController;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.logic.MovementSystem;
import toniarts.openkeeper.game.logic.PayDaySystem;
import toniarts.openkeeper.game.logic.PlayerSpellbookSystem;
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
 * Tick the original pay day, CreaturePay and collecting the pay from a Treasury on a synthetic level.
 * Fields: name|seed|treasuries x,y,w,h;... or -|pay,max gold held,time before first pay day,pay day frequency,
 * delay before pay re-evaluation,max gold per treasury tile|ticks|starts x,y;...|expected|
 * optional: gold put in the treasuries at the start, sum[@x,y];...|optional: research points, adds a library at 1..3 x 1..3|
 * optional: anger no pay[,anger no work], then the description ends with :m<the CreatureMood counters>.
 */
class PayParityTest {
    private static final short OWNER = 3;
    private static final int WIDTH = 9, HEIGHT = 6, TICKS_PER_SEC = 30;
    private static final int GOLD_PILE = ObjectsController.OBJECT_GOLD_PILE_ID;

    @Test
    void matchesPay() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_PAY_TRACE")))) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|");
            String actual = replay(fields);
            if (!actual.equals(fields[6])) differences.add(fields[0] + " | " + actual);
        }
        assertEquals(List.of(), differences, "Pay trace mismatches (Java transitions)");
    }

    private static String replay(String[] fields) throws Exception {
        var data = new DefaultEntityData();
        double[] time = {0};
        IGameTimer timer = () -> time[0];
        String[] values = fields[3].split(",");
        int ticks = Integer.parseInt(fields[4]);
        boolean research = fields.length > 8 && !fields[8].isEmpty();
        boolean moody = fields.length > 9;

        var treasury = new Room();
        treasury.setRoomId((short) 1);
        treasury.setName("Treasury");
        treasury.setFlags(EnumSet.of(Room.RoomFlag.PLACEABLE_ON_LAND, Room.RoomFlag.BUILDABLE));
        treasury.setObjects(List.of((short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0));
        var library = new Room();
        library.setRoomId((short) 6);
        library.setFlags(EnumSet.of(Room.RoomFlag.BUILDABLE, Room.RoomFlag.HAS_WALLS,
                Room.RoomFlag.SPECIAL_TILES, Room.RoomFlag.SPECIAL_WALLS));
        library.setObjects(List.of((short) 64, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0));
        var spell = new KeeperSpell();
        spell.setKeeperSpellId((short) 8);
        var step = new Variable.ResearchOrder();
        step.setType(Variable.ResearchOrder.ResearchOrderType.SPELL);
        step.setTypeId(8);
        step.setResearchPoints(research ? Integer.parseInt(fields[8]) : 1000);
        var levelData = new GameLevel();
        levelData.setTicksPerSec(TICKS_PER_SEC);
        var shelf = LibraryResearchParityTest.definition(64);
        shelf.setWidth(0.5f);
        var book = LibraryResearchParityTest.definition(4, GameObject.ObjectFlag.OBJECT_TYPE_SPELL_BOOK);
        var pile = LibraryResearchParityTest.definition(GOLD_PILE, GameObject.ObjectFlag.OBJECT_TYPE_GOLD);
        // No art for the smaller piles: StoredGoldVisuals leaves the view state alone
        pile.setAdditionalResources(List.of());

        var creature = definition(values);
        if (moody) {
            String[] anger = fields[9].split(",");
            creature.getAttributes().setAngerNoPay(Short.parseShort(anger[0]));
            if (anger.length > 1) creature.getAttributes().setAngerNoWork(Short.parseShort(anger[1]));
        }
        var placements = new ArrayList<Thing.KeeperCreature>();
        for (String start : fields[5].split(";")) {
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
        var settings = new HashMap<Variable.MiscVariable.MiscType, Variable.MiscVariable>();
        for (var type : List.of(Variable.MiscVariable.MiscType.CREATURE_CRITICAL_HEALTH_PERCENTAGE_OF_MAX,
                Variable.MiscVariable.MiscType.GAMBLING_MODIFY_CREATURE_MONEY_MONEY_PER_SECOND,
                Variable.MiscVariable.MiscType.WORKER_FULL_GOLD_MARGIN,
                Variable.MiscVariable.MiscType.MAX_GOLD_PILE_OUTSIDE_TREASURY,
                Variable.MiscVariable.MiscType.CREATURE_SLEEPS_WHEN_BELOW_PERCENT_HEALTH,
                Variable.MiscVariable.MiscType.PAY_DAY_CUT_OFF_TIME_SECONDS,
                Variable.MiscVariable.MiscType.CANNOT_SLEEP_MODIFY_CREATURE_HEALTH_PER_SECOND)) {
            settings.put(type, misc(type, 0));
        }
        settings.put(Variable.MiscVariable.MiscType.TIME_BEFORE_FIRST_PAY_DAY_SECONDS,
                misc(Variable.MiscVariable.MiscType.TIME_BEFORE_FIRST_PAY_DAY_SECONDS, Integer.parseInt(values[2])));
        settings.put(Variable.MiscVariable.MiscType.PAY_DAY_FREQUENCY_SECONDS,
                misc(Variable.MiscVariable.MiscType.PAY_DAY_FREQUENCY_SECONDS, Integer.parseInt(values[3])));
        settings.put(Variable.MiscVariable.MiscType.DELAY_BEFORE_PAY_REEVALUATION_SECONDS,
                misc(Variable.MiscVariable.MiscType.DELAY_BEFORE_PAY_REEVALUATION_SECONDS, Integer.parseInt(values[4])));
        settings.put(Variable.MiscVariable.MiscType.MAX_GOLD_PER_TREASURY_TILE,
                misc(Variable.MiscVariable.MiscType.MAX_GOLD_PER_TREASURY_TILE, Integer.parseInt(values[5])));
        var kwd = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getObject" -> switch ((int) a[0]) {
                case 4 -> book;
                case 64 -> shelf;
                case GOLD_PILE -> pile;
                default -> LibraryResearchParityTest.definition((int) a[0]);
            };
            case "getGameLevel" -> levelData;
            case "getCreature" -> creature;
            case "getImp" -> new Creature();
            case "getCreatureStats" -> null;
            case "getThings" -> a != null && a[0] == Thing.KeeperCreature.class ? placements : List.of();
            case "getKeeperSpellById" -> spell;
            case "getResearchOrder" -> List.of(step);
            case "getVariables" -> settings;
            default -> throw new AssertionError(m.getName());
        });
        // LibraryResearchParityTest.keeper, with both room types and the gold and stats of the keeper
        var keeper = new Keeper(false, OWNER);
        var spells = new PlayerSpellControl(keeper, List.of(spell));
        spells.setTypeAvailable(spell, true, false);
        var roomControl = new PlayerRoomControl(keeper, List.of(library, treasury));
        roomControl.setTypeAvailableWhenOwned(library);
        roomControl.setTypeAvailableWhenOwned(treasury);
        var researchControl = new PlayerResearchControl(keeper, kwd);
        researchControl.initialize();
        var gold = new PlayerGoldControl(keeper);
        var stats = new PlayerStatsControl();
        var player = proxy(IPlayerController.class, (p, m, a) -> switch (m.getName()) {
            case "getKeeper" -> keeper;
            case "getSpellControl" -> spells;
            case "getRoomControl" -> roomControl;
            case "getResearchControl" -> researchControl;
            case "getGoldControl" -> gold;
            case "getStatsControl" -> stats;
            default -> throw new AssertionError(m.getName());
        });
        var level = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayer" -> (short) a[0] == OWNER ? player.getKeeper() : null;
            case "getLevelData" -> kwd;
            default -> throw new AssertionError(m.getName());
        });

        IMapController[] mapRef = new IMapController[1];
        GameWorldController[] original = new GameWorldController[1];
        var world = proxy(IGameWorldController.class, (p, m, a) -> switch (m.getName()) {
            case "getMapController" -> mapRef[0];
            case "addListener" -> null;
            // The original gold bookkeeping of the rooms and the player
            case "substractGold", "addGold" -> m.invoke(original[0], a);
            default -> throw new AssertionError(m.getName());
        });
        var game = proxy(IGameController.class, (p, m, a) -> switch (m.getName()) {
            case "getGameWorldController" -> world;
            default -> throw new AssertionError(m.getName());
        });
        var objectLevel = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayer" -> (short) a[0] == OWNER || (short) a[0] == Player.NEUTRAL_PLAYER_ID ? player.getKeeper() : null;
            default -> throw new AssertionError(m.getName());
        });
        var objects = new ObjectsController(kwd, data, settings, timer, game, objectLevel);
        var rooms = new ArrayList<IRoomController>();
        LibraryController libraryRoom = null;
        if (research) {
            var instance = new RoomInstance(library);
            instance.setOwnerId(OWNER);
            for (int x = 1; x <= 3; x++) {
                for (int y = 1; y <= 3; y++) instance.addCoordinate(new Point(x, y));
            }
            instance.setWallSections(List.of());
            libraryRoom = new LibraryController(data.createEntity(), data, kwd, instance, objects, timer);
            libraryRoom.construct();
            rooms.add(libraryRoom);
        }
        var treasuries = new ArrayList<TreasuryController>();
        if (!fields[2].equals("-")) {
            for (String area : fields[2].split(";")) {
                String[] rect = area.split(",");
                int x0 = Integer.parseInt(rect[0]), y0 = Integer.parseInt(rect[1]);
                int w = Integer.parseInt(rect[2]), h = Integer.parseInt(rect[3]);
                var instance = new RoomInstance(treasury);
                instance.setOwnerId(OWNER);
                for (int x = x0; x < x0 + w; x++) {
                    for (int y = y0; y < y0 + h; y++) instance.addCoordinate(new Point(x, y));
                }
                instance.setWallSections(List.of());
                var room = new TreasuryController(data.createEntity(), data, kwd, instance, objects, settings, timer);
                room.construct();
                rooms.add(room);
                treasuries.add(room);
            }
        }
        player.getRoomControl().init(rooms);

        var map = mapRef[0] = map(rooms);
        // GameWorldController as built by the game, holding only what its gold bookkeeping uses
        var unsafeField = sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
        unsafeField.setAccessible(true);
        var unsafe = (sun.misc.Unsafe) unsafeField.get(null);
        original[0] = (GameWorldController) unsafe.allocateInstance(GameWorldController.class);
        var mapField = GameWorldController.class.getDeclaredField("mapController");
        mapField.setAccessible(true);
        mapField.set(original[0], map);
        var playersField = GameWorldController.class.getDeclaredField("playerControllers");
        playersField.setAccessible(true);
        playersField.set(original[0], Map.of(OWNER, player));
        // initPlayerMoney: the gold rooms make the room for the keeper's gold
        for (IRoomController room : rooms) {
            if (room.canStoreGold()) {
                gold.setGoldMax(gold.getGoldMax() + room.getObjectControl(ObjectType.GOLD).getMaxCapacity());
            }
        }
        if (fields.length > 7 && !fields[7].isEmpty()) {
            for (String deposit : fields[7].split(";")) {
                String[] parts = deposit.split("@");
                Point at = null;
                if (parts.length > 1) {
                    String[] pos = parts[1].split(",");
                    at = new Point(Integer.parseInt(pos[0]), Integer.parseInt(pos[1]));
                }
                world.addGold(OWNER, at, Integer.parseInt(parts[0]));
            }
        }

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
        var keepers = data.findEntities(null, CreatureComponent.class).stream().sorted()
                .map(id -> new CreatureController(id, data, kwd.getCreature(data.getComponent(id, CreatureComponent.class).creatureId),
                        navigation, tasks, timer, settings, creatures, lookup, map, level, objects, null, null)).toList();
        assertEquals(placements.size(), keepers.size());

        var events = new ArrayList<String>();
        events.add("max=" + gold.getGoldMax() + " pay=" + data.getComponent(keepers.getFirst().getEntityId(), CreatureComponent.class).pay);
        ((Random) Utils.getRandom()).setSeed(Long.parseLong(fields[1]));
        var payDays = new PayDaySystem(data, kwd, timer, List.of(player), settings);
        var books = new PlayerSpellbookSystem(data, kwd, List.of(player));
        var movement = new MovementSystem(data, map);
        // Changes only: the keeper's gold and the treasury, then each creature
        String previous = "";
        var descriptions = new HashMap<Integer, String>();
        for (int tick = 1; tick <= ticks; tick++) {
            time[0] = (double) tick / TICKS_PER_SEC;
            lookup.processTick(1f / TICKS_PER_SEC);
            navigation.processTick(0);
            // GameLoopManager: PayDaySystem, PlayerSpellbookSystem, then CreatureAiSystem
            payDays.processTick(1f / TICKS_PER_SEC);
            books.processTick(0);
            keepers.forEach(c -> c.processTick(1f / TICKS_PER_SEC));
            String state = "gold=" + player.getKeeper().getGold() + " paydays=" + stats.getPayDays();
            if (!treasuries.isEmpty()) {
                state += " cap=" + String.join(",", treasuries.stream()
                        .map(room -> String.valueOf(room.getObjectControl(ObjectType.GOLD).getCurrentCapacity())).toList()) + " piles="
                        + String.join("/", data.findEntities(null, Gold.class, ObjectComponent.class).stream()
                                .filter(id -> data.getComponent(id, ObjectComponent.class).objectId == GOLD_PILE)
                                .map(id -> new Object[]{WorldUtils.vectorToPoint(data.getComponent(id, Position.class).position),
                                        data.getComponent(id, Gold.class).gold})
                                .sorted(Comparator.comparingInt((Object[] o) -> ((Point) o[0]).y).thenComparingInt(o -> ((Point) o[0]).x))
                                .map(o -> point((Point) o[0]) + ":" + o[1]).toList());
            }
            if (libraryRoom != null) {
                var known = player.getKeeper().getAvailableSpells().getFirst();
                state += " books=" + libraryRoom.getObjectControl(ObjectType.SPELL_BOOK).getCurrentCapacity()
                        + " spell=" + (known.isUpgraded() ? 2 : known.isDiscovered() ? 1 : 0);
            }
            if (!state.equals(previous)) {
                events.add(tick + " " + state);
                previous = state;
            }
            for (int i = 0; i < keepers.size(); i++) {
                String description = keeper(data, keepers.get(i), moody);
                if (!description.equals(descriptions.put(i, description))) {
                    events.add(tick + " @" + i + "=" + description);
                }
            }
            movement.processTick(1f / 60);
            movement.processTick(1f / 60);
        }
        movement.stop();
        payDays.stop();
        books.stop();
        lookup.stop();
        tasks.stop();
        return String.join(";", events);
    }

    /**
     * Tile, AI state, CreaturePay unpaid/attempts/next attempt time (- without one), the task
     * TYPE:<location>@<work position>:walk|work or ~<wander target>, then $<gold carried>, and with moody
     * :m<general,no food,no lair,no work,no pay,other> of CreatureMood (- without one).
     */
    private static String keeper(DefaultEntityData data, CreatureController c, boolean moody) {
        var at = point(c.getCreatureCoordinates());
        var pay = data.getComponent(c.getEntityId(), CreaturePay.class);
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
        String owed = pay == null ? "-" : pay.unpaid + "/" + pay.attempts + "/"
                + String.format(Locale.ROOT, "%.4f", pay.nextAttemptTime) + (pay.skipNextPayDay ? "/skip" : "");
        var mood = data.getComponent(c.getEntityId(), CreatureMood.class);
        return at + ":" + c.getStateMachine().getCurrentState() + ":" + owed + ":" + job + ":$"
                + data.getComponent(c.getEntityId(), Gold.class).gold + (!moody ? "" : ":m" + (mood == null ? "-"
                : mood.general + "," + mood.noFood + "," + mood.noLair + "," + mood.noWork + "," + mood.noPay + "," + mood.other));
    }

    private static String point(Point p) {
        return p.x + "," + p.y;
    }

    private static Creature definition(String[] values) {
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
        attr.setPay(Integer.parseInt(values[0]));
        attr.setMaxGoldHeld(Integer.parseInt(values[1]));
        var art = new ArtResource();
        art.setData(ArtResource.KEY_FRAMES, 30);
        art.setData(ArtResource.KEY_FPS, 25);
        creature.setAnimation(Creature.AnimationType.RESEARCHING, art);
        return creature;
    }

    private static Variable.MiscVariable misc(Variable.MiscVariable.MiscType type, int value) {
        var variable = new Variable.MiscVariable();
        variable.setVariableId(type);
        variable.setValue(value);
        return variable;
    }

    private static IRoomController roomAt(List<IRoomController> rooms, Point at) {
        return rooms.stream().filter(room -> room.getRoomInstance().hasCoordinate(at)).findFirst().orElse(null);
    }

    private static IMapController map(List<IRoomController> rooms) {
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
                yield roomAt(rooms, at) != null ? floor : edge ? solid : land;
            }
            case "getRoomControllerByCoordinates" -> roomAt(rooms, (Point) a[0]);
            case "getRoomController" -> rooms.stream().filter(room -> room.getEntityId().equals(a[0])).findFirst().orElse(null);
            case "getRoomControllers" -> rooms;
            case "getRoomsByFunction" -> a[1] != null && (short) a[1] != OWNER ? List.of()
                    : rooms.stream().filter(room -> room.hasObjectControl((ObjectType) a[0])).toList();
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
