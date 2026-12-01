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
import toniarts.openkeeper.game.component.CreatureComponent;
import toniarts.openkeeper.game.component.CreatureFall;
import toniarts.openkeeper.game.component.CreatureMood;
import toniarts.openkeeper.game.component.CreatureSleep;
import toniarts.openkeeper.game.component.Health;
import toniarts.openkeeper.game.component.Navigation;
import toniarts.openkeeper.game.component.Owner;
import toniarts.openkeeper.game.component.Position;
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
import toniarts.openkeeper.game.controller.room.IRoomController;
import toniarts.openkeeper.game.controller.room.LairController;
import toniarts.openkeeper.game.controller.room.LibraryController;
import toniarts.openkeeper.game.controller.room.ThreeByThreeController;
import toniarts.openkeeper.game.controller.creature.CreatureState;
import toniarts.openkeeper.game.event.GameEventService;
import toniarts.openkeeper.game.logic.CreatureMoodSystem;
import toniarts.openkeeper.game.logic.CreatureSleepSystem;
import toniarts.openkeeper.game.logic.HealthSystem;
import toniarts.openkeeper.game.logic.MovementSystem;
import toniarts.openkeeper.game.logic.PlayerSpellbookSystem;
import toniarts.openkeeper.game.logic.PositionSystem;
import toniarts.openkeeper.game.map.IMapDataInformation;
import toniarts.openkeeper.game.map.IMapTileController;
import toniarts.openkeeper.game.navigation.NavigationService;
import toniarts.openkeeper.game.task.TaskManager;
import com.jme3.math.FastMath;
import toniarts.openkeeper.utils.Point;
import toniarts.openkeeper.utils.Utils;
import toniarts.openkeeper.utils.WorldUtils;

import static org.junit.jupiter.api.Assertions.assertEquals;

/**
 * Tick the original health and mood of creatures that are not workers: HealthSystem with the lair
 * recuperation, own land regeneration and the damage of the tired creature that can't sleep, on the
 * scene of LairParityTest.
 * Fields: name|seed|lair x,y,w,h|time awake,time sleep,lair object,initial health %,sleeps below health %|ticks|
 * starts x,y;... (n prefix: a neutral bystander)|expected|health in lair per second,cannot sleep health per second,
 * own land health increase,generates a dead body (0/1).
 * Optional 9th field, the mood: anger no lair,anger no food,anger no work,unhappy threshold %,anger in lair per second,
 * hatchery (- not in the level, k known but not available, h available),hunger fill,hunger rate[,horny]. With it
 * CreatureMoodSystem ticks after CreatureSleepSystem and the creatures show their six anger counters.
 * Optional 10th field, the mood jobs: unhappy jobs/angry jobs/portal, the jobs as TYPE:chance,... (- none), padded
 * with NONE to the 2 and 3 jobs of a real creature; the portal as its middle x,y,owner (- none). With it FastMath.rand
 * is seeded too, the state shows the owners, and the creatures show a falling mark and the facing of a sulker. An
 * optional 4th part "lib" adds the Library on 1..3,1..3 (the only room type of the keeper) for the liked RESEARCH.
 */
class MoodParityTest {
    private static final short OWNER = 3;
    private static final int WIDTH = 9, HEIGHT = 6, TICKS_PER_SEC = 30;

    @Test
    void matchesHealthAndMood() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_MOOD_TRACE")))) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|");
            String actual = replay(fields);
            if (!actual.equals(fields[6])) differences.add(fields[0] + " | " + actual);
        }
        assertEquals(List.of(), differences, "Mood trace mismatches (Java transitions)");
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
        String[] health = fields[7].split(",");
        String[] mood = fields.length > 8 ? fields[8].split(",") : null;
        String[] jobs = fields.length > 9 ? fields[9].split("/", -1) : null;
        // The Library on 1..3,1..3 for the liked job RESEARCH, as the 4th part "lib" of the mood jobs
        boolean research = jobs != null && jobs.length > 3 && jobs[3].equals("lib");

        // The lair as in Rooms.kwd has no furniture, beds are made by the creatures
        var lair = new Room();
        lair.setRoomId((short) 2);
        lair.setFlags(EnumSet.of(Room.RoomFlag.PLACEABLE_ON_LAND, Room.RoomFlag.BUILDABLE));
        lair.setObjects(List.of((short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0));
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
        step.setResearchPoints(1000);
        var levelData = new GameLevel();
        levelData.setTicksPerSec(TICKS_PER_SEC);
        var shelf = LibraryResearchParityTest.definition(64);
        shelf.setWidth(0.5f);
        var book = LibraryResearchParityTest.definition(4, GameObject.ObjectFlag.OBJECT_TYPE_SPELL_BOOK);

        var creature = definition(values);
        creature.getAttributes().setOwnLandHealthIncrease(Short.parseShort(health[2]));
        if (Integer.parseInt(health[3]) != 0) creature.getFlags().add(Creature.CreatureFlag.GENERATE_DEAD_BODY);
        Room hatchery = null;
        if (mood != null) {
            var attr = creature.getAttributes();
            attr.setAngerNoLair(Short.parseShort(mood[0]));
            attr.setAngerNoFood(Short.parseShort(mood[1]));
            attr.setAngerNoWork(Short.parseShort(mood[2]));
            attr.setUnhappyThreshold(Short.parseShort(mood[3]));
            attr.setHungerFill(Short.parseShort(mood[6]));
            attr.setHungerRate(Float.parseFloat(mood[7]));
            if (mood.length > 8 && mood[8].equals("horny")) creature.getFlags().add(Creature.CreatureFlag.IS_HORNY);
            if (!mood[5].equals("-")) {
                hatchery = new Room();
                hatchery.setRoomId((short) 4);
                hatchery.setFlags(EnumSet.of(Room.RoomFlag.PLACEABLE_ON_LAND, Room.RoomFlag.HAS_WALLS,
                        Room.RoomFlag.BUILDABLE, Room.RoomFlag.SPECIAL_WALLS, Room.RoomFlag.HAS_FLAME));
            }
        }
        Room hatcheryRoom = hatchery;
        Room portal = null;
        if (jobs != null) {
            creature.setUnhappyJobs(jobs(jobs[0], 2));
            creature.setAngryJobs(jobs(jobs[1], 3));
            if (!jobs[2].equals("-")) {
                portal = new Room();
                portal.setRoomId((short) 12);
                portal.setTileConstruction(Room.TileConstruction._3_BY_3);
                portal.setFlags(EnumSet.of(Room.RoomFlag.PLACEABLE_ON_LAND));
                portal.setObjects(List.of((short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0));
            }
        }
        Room portalRoom = portal;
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
            placement.setInitialHealth(Integer.parseInt(values[3]));
            placement.setFlags(EnumSet.of(Thing.Creature.CreatureFlag.WILL_FIGHT));
            placements.add(placement);
        }
        var variables = new HashMap<Variable.MiscVariable.MiscType, Variable.MiscVariable>();
        variables.put(Variable.MiscVariable.MiscType.CANNOT_SLEEP_MODIFY_CREATURE_HEALTH_PER_SECOND,
                misc(Variable.MiscVariable.MiscType.CANNOT_SLEEP_MODIFY_CREATURE_HEALTH_PER_SECOND, Integer.parseInt(health[1])));
        var kwd = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getObject" -> switch ((int) a[0]) {
                case 4 -> book;
                case 64 -> shelf;
                default -> LibraryResearchParityTest.definition((int) a[0]); // the bed and pillars
            };
            case "getGameLevel" -> levelData;
            case "getCreature" -> (short) a[0] == bystander.getId() ? bystander : creature;
            case "getImp" -> new Creature();
            case "getCreatureStats" -> null;
            case "getThings" -> a != null && a[0] == Thing.KeeperCreature.class ? placements
                    : a != null && a[0] == Thing.NeutralCreature.class ? neutrals : List.of();
            case "getKeeperSpellById" -> spell;
            case "getResearchOrder" -> List.of(step);
            case "getVariables" -> variables;
            case "getRoomById" -> (int) a[0] == 2 ? lair : (int) a[0] == 4 ? hatcheryRoom : (int) a[0] == 12 ? portalRoom : null;
            default -> throw new AssertionError(m.getName());
        });
        var player = LibraryResearchParityTest.keeper(OWNER, kwd, spell, research ? library : lair);
        if (mood != null && mood[5].equals("h")) player.getRoomControl().setTypeAvailable(hatchery, true, true);
        var level = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayer" -> (short) a[0] == OWNER ? player.getKeeper() : null;
            case "getLevelData" -> kwd;
            default -> throw new AssertionError(m.getName());
        });
        var settings = new HashMap<Variable.MiscVariable.MiscType, Variable.MiscVariable>();
        for (var type : List.of(Variable.MiscVariable.MiscType.CREATURE_CRITICAL_HEALTH_PERCENTAGE_OF_MAX,
                Variable.MiscVariable.MiscType.GAMBLING_MODIFY_CREATURE_MONEY_MONEY_PER_SECOND,
                Variable.MiscVariable.MiscType.WORKER_FULL_GOLD_MARGIN,
                Variable.MiscVariable.MiscType.MAX_GOLD_PILE_OUTSIDE_TREASURY)) {
            settings.put(type, new Variable.MiscVariable());
        }
        settings.put(Variable.MiscVariable.MiscType.CREATURE_SLEEPS_WHEN_BELOW_PERCENT_HEALTH, misc(
                Variable.MiscVariable.MiscType.CREATURE_SLEEPS_WHEN_BELOW_PERCENT_HEALTH, Integer.parseInt(values[4])));
        // HealthSystem: the knocked out creature doesn't die within the scene
        settings.put(Variable.MiscVariable.MiscType.CREATURE_DYING_STATE_DURATION_SECONDS, misc(
                Variable.MiscVariable.MiscType.CREATURE_DYING_STATE_DURATION_SECONDS, 1000));
        settings.put(Variable.MiscVariable.MiscType.PRISON_MODIFY_CREATURE_HEALTH_PER_SECOND, misc(
                Variable.MiscVariable.MiscType.PRISON_MODIFY_CREATURE_HEALTH_PER_SECOND, 0));
        settings.put(Variable.MiscVariable.MiscType.MODIFY_HEALTH_OF_CREATURE_IN_LAIR_PER_SECOND, misc(
                Variable.MiscVariable.MiscType.MODIFY_HEALTH_OF_CREATURE_IN_LAIR_PER_SECOND, Integer.parseInt(health[0])));
        settings.put(Variable.MiscVariable.MiscType.MODIFY_ANGER_OF_CREATURE_IN_LAIR_PER_SECOND, misc(
                Variable.MiscVariable.MiscType.MODIFY_ANGER_OF_CREATURE_IN_LAIR_PER_SECOND, mood == null ? 0 : Integer.parseInt(mood[4])));

        IMapController[] mapRef = new IMapController[1];
        // HealthSystem.processUnconscious строит контроллер через CreaturesController.createController,
        // а тот берёт службы у IGameController
        ObjectsController[] objectsRef = new ObjectsController[1];
        NavigationService[] navigationRef = new NavigationService[1];
        TaskManager[] tasksRef = new TaskManager[1];
        PositionSystem[] lookupRef = new PositionSystem[1];
        var world = proxy(IGameWorldController.class, (p, m, a) -> switch (m.getName()) {
            case "getMapController" -> mapRef[0];
            case "addListener" -> null;
            case "getObjectsController" -> objectsRef[0];
            case "getShotsController" -> null;
            default -> throw new AssertionError(m.getName());
        });
        var events = proxy(GameEventService.class, (p, m, a) -> switch (m.getName()) {
            case "emit", "emitToPlayer" -> null;
            default -> throw new AssertionError(m.getName());
        });
        var game = proxy(IGameController.class, (p, m, a) -> switch (m.getName()) {
            case "getGameWorldController" -> world;
            case "getNavigationService" -> navigationRef[0];
            case "getTaskManager" -> tasksRef[0];
            case "getEntityLookupService" -> lookupRef[0];
            case "getGameEventService" -> events;
            default -> throw new AssertionError(m.getName());
        });
        var objectLevel = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayer" -> (short) a[0] == OWNER || (short) a[0] == Player.NEUTRAL_PLAYER_ID ? player.getKeeper() : null;
            default -> throw new AssertionError(m.getName());
        });
        var objects = objectsRef[0] = new ObjectsController(kwd, data, settings, timer, game, objectLevel);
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
        var instance = new RoomInstance(lair);
        instance.setOwnerId(OWNER);
        for (int x = x0; x < x0 + w; x++) {
            for (int y = y0; y < y0 + h; y++) instance.addCoordinate(new Point(x, y));
        }
        instance.setWallSections(List.of());
        var lairRoom = new LairController(data.createEntity(), data, kwd, instance, objects, timer);
        lairRoom.construct();
        rooms.add(lairRoom);
        player.getRoomControl().init(rooms);
        if (portal != null) {
            String[] middle = jobs[2].split(",");
            int px = Integer.parseInt(middle[0]), py = Integer.parseInt(middle[1]);
            var entrance = new RoomInstance(portal);
            entrance.setOwnerId(Short.parseShort(middle[2]));
            for (int x = px - 1; x <= px + 1; x++) {
                for (int y = py - 1; y <= py + 1; y++) entrance.addCoordinate(new Point(x, y));
            }
            entrance.setWallSections(List.of());
            rooms.add(new ThreeByThreeController(data.createEntity(), data, kwd, entrance, objects, timer));
        }

        var map = mapRef[0] = map(rooms);
        var creatures = new CreaturesController(kwd, data, settings, timer, game, map, level);
        // No doors in the scene. PositionSystem keeps its wrappers in a map keyed by class, so a null
        // wrapper can come first on another JVM and fail getEntityController
        var noDoors = proxy(IDoorsController.class, (p, m, a) -> switch (m.getName()) {
            case "isValidEntity" -> false;
            default -> throw new AssertionError(m.getName());
        });
        var lookup = lookupRef[0] = new PositionSystem(map, data, creatures, noDoors, objects);
        var navigation = navigationRef[0] = new NavigationService(map, lookup);
        var tasks = tasksRef[0] = new TaskManager(data, world, map, objects, creatures, navigation, List.of(player), level, lookup, settings);
        var keepers = data.findEntities(null, CreatureComponent.class).stream().sorted()
                .map(id -> (CreatureController) creatures.createController(id)).toList();
        assertEquals(placements.size() + neutrals.size(), keepers.size());

        var trace = new ArrayList<String>();
        trace.add("max=" + lairRoom.getObjectControl(ObjectType.LAIR).getMaxCapacity());
        ((Random) Utils.getRandom()).setSeed(Long.parseLong(fields[1]));
        if (jobs != null) FastMath.rand.setSeed(Long.parseLong(fields[1]));
        var sleep = new CreatureSleepSystem(data, kwd, timer);
        var moodSystem = mood == null ? null : new CreatureMoodSystem(data, kwd, List.of(player), timer, settings);
        var healthSystem = new HealthSystem(data, lookup, settings, creatures, level, List.of(player), map, timer, events);
        var books = new PlayerSpellbookSystem(data, kwd, List.of(player));
        var movement = new MovementSystem(data, map);
        // Changes only: the lair room, then each creature
        String previous = "";
        var descriptions = new HashMap<Integer, String>();
        for (int tick = 1; tick <= ticks; tick++) {
            time[0] = (double) tick / TICKS_PER_SEC;
            lookup.processTick(1f / TICKS_PER_SEC);
            navigation.processTick(0);
            // GameLoopManager: CreatureSleepSystem, PlayerSpellbookSystem, then CreatureAiSystem
            sleep.processTick(1f / TICKS_PER_SEC);
            // GameLoopManager: CreatureMoodSystem right after CreatureSleepSystem
            if (moodSystem != null) moodSystem.processTick(1f / TICKS_PER_SEC);
            // GameLoopManager: HealthSystem after CreatureSleepSystem, before PlayerSpellbookSystem
            healthSystem.processTick(1f / TICKS_PER_SEC);
            books.processTick(0);
            keepers.forEach(c -> c.processTick(1f / TICKS_PER_SEC));
            var control = lairRoom.getObjectControl(ObjectType.LAIR);
            String state = "cap=" + control.getCurrentCapacity() + " lairs=" + String.join("/",
                    data.findEntities(null, Position.class).stream().sorted()
                            .filter(id -> data.getComponent(id, CreatureComponent.class) == null && isBed(data, id))
                            .map(id -> {
                                var position = data.getComponent(id, Position.class);
                                return point(WorldUtils.vectorToPoint(position.position))
                                        + String.format(Locale.ROOT, "@%.4f", position.rotation);
                            }).toList());
            if (libraryRoom != null) {
                var known = player.getKeeper().getAvailableSpells().getFirst();
                state += " books=" + libraryRoom.getObjectControl(ObjectType.SPELL_BOOK).getCurrentCapacity()
                        + " spell=" + (known.isUpgraded() ? 2 : known.isDiscovered() ? 1 : 0);
            }
            if (!neutrals.isEmpty() || jobs != null) {
                state += " owners=" + String.join(",", keepers.stream()
                        .map(c -> String.valueOf(data.getComponent(c.getEntityId(), Owner.class).ownerId)).toList());
            }
            if (!state.equals(previous)) {
                trace.add(tick + " " + state);
                previous = state;
            }
            for (int i = 0; i < keepers.size(); i++) {
                String description = keeper(data, keepers.get(i), mood != null) + (jobs != null ? moodJob(data, keepers.get(i)) : "");
                if (!description.equals(descriptions.put(i, description))) {
                    trace.add(tick + " @" + i + "=" + description);
                }
            }
            movement.processTick(1f / 60);
            movement.processTick(1f / 60);
        }
        movement.stop();
        sleep.stop();
        if (moodSystem != null) moodSystem.stop();
        healthSystem.stop();
        books.stop();
        lookup.stop();
        tasks.stop();
        return String.join(";", trace);
    }

    private static boolean isBed(DefaultEntityData data, com.simsilica.es.EntityId id) {
        var object = data.getComponent(id, toniarts.openkeeper.game.component.ObjectComponent.class);
        return object != null && object.objectId == BED;
    }

    private static final int BED = 100;

    /**
     * Tile, AI state, sleep need, the task TYPE:<location>@<work position>:walk|work or ~<wander target>,
     * then L<lair tile> (x when the bed is gone), then hp<health>. A sleeper also shows its exact place and facing.
     * With the mood: then the chickens still needed and m<general,food,lair,work,pay,other>.
     */
    private static String keeper(DefaultEntityData data, CreatureController c, boolean moody) {
        var at = point(c.getCreatureCoordinates());
        var sleep = data.getComponent(c.getEntityId(), CreatureSleep.class);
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
        String lair = "-";
        if (sleep != null && sleep.lairObjectId != null) {
            var bed = data.getComponent(sleep.lairObjectId, Position.class);
            lair = bed == null ? "x" : point(WorldUtils.vectorToPoint(bed.position));
        }
        var aiState = c.getStateMachine().getCurrentState();
        String exact = "";
        if (aiState == CreatureState.SLEEPING) {
            var position = data.getComponent(c.getEntityId(), Position.class);
            exact = String.format(Locale.ROOT, "@%.4f,%.4f,%.4f", position.position.x, position.position.z, position.rotation);
        }
        var health = data.getComponent(c.getEntityId(), Health.class);
        return at + ":" + aiState + exact + ":" + (sleep == null ? "-" : sleep.sleepNeed) + ":" + job + ":L" + lair
                + ":hp" + (health == null ? "-" : health.health) + (moody ? mood(data, c) : "");
    }

    private static String mood(DefaultEntityData data, CreatureController c) {
        var hunger = data.getComponent(c.getEntityId(), toniarts.openkeeper.game.component.CreatureHunger.class);
        var mood = data.getComponent(c.getEntityId(), CreatureMood.class);
        return ":f" + (hunger == null ? "-" : hunger.amountNeeded) + ":m" + (mood == null ? "-" : mood.general + ","
                + mood.noFood + "," + mood.noLair + "," + mood.noWork + "," + mood.noPay + "," + mood.other);
    }

    /** A falling creature shows :fall, a sulker at work its facing. */
    private static String moodJob(DefaultEntityData data, CreatureController c) {
        String mark = data.getComponent(c.getEntityId(), CreatureFall.class) != null ? ":fall" : "";
        var task = c.getAssignedTask();
        var state = data.getComponent(c.getEntityId(), TaskComponent.class);
        if (task != null && task.getTaskType() == toniarts.openkeeper.game.task.TaskType.SULK && state != null && state.taskStarted) {
            mark += String.format(Locale.ROOT, ":r%.4f", data.getComponent(c.getEntityId(), Position.class).rotation);
        }
        return mark;
    }

    private static Creature.JobPreference[] jobs(String spec, int size) {
        var jobs = new Creature.JobPreference[size];
        String[] given = spec.equals("-") ? new String[0] : spec.split(",");
        for (int i = 0; i < size; i++) {
            var job = new Creature.JobPreference();
            job.setJobType(i < given.length ? Creature.JobType.valueOf(given[i].split(":")[0]) : Creature.JobType.NONE);
            job.setChance(i < given.length ? Short.parseShort(given[i].split(":")[1]) : 0);
            jobs[i] = job;
        }
        return jobs;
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
        creature.setLairObjectId(Short.parseShort(values[2]));
        var pref = new Creature.JobPreference();
        pref.setJobType(Creature.JobType.RESEARCH);
        pref.setChance((short) 100);
        creature.setHappyJobs(new Creature.JobPreference[]{pref});
        var attr = creature.getAttributes();
        attr.setWidth(0.75f);
        attr.setHp(100);
        attr.setSpeed(2f);
        attr.setResearchPerSecond(80);
        attr.setTimeAwake(Integer.parseInt(values[0]));
        attr.setTimeSleep(Integer.parseInt(values[1]));
        var art = new ArtResource();
        art.setData(ArtResource.KEY_FRAMES, 30);
        art.setData(ArtResource.KEY_FPS, 25);
        creature.setAnimation(Creature.AnimationType.RESEARCHING, art);
        return creature;
    }

    /** A creature with no jobs and no bed, for the neutral creatures a keeper's creature may come across. */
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
                    case "getOwnerId" -> {
                        var room = roomAt(rooms, at);
                        yield room != null ? room.getOwnerId() : OWNER;
                    }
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
            case "getRoomControllers" -> rooms;
            case "isSolid" -> {
                var at = (Point) a[0];
                yield roomAt(rooms, at) == null && (at.x == 0 || at.y == 0 || at.x == WIDTH - 1 || at.y == HEIGHT - 1);
            }
            case "getRoomController" -> rooms.stream().filter(room -> room.getEntityId().equals(a[0])).findFirst().orElse(null);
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
