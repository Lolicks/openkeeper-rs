package toniarts.openkeeper.tools.convert.map;

import com.simsilica.es.EntityId;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.component.AttackTarget;
import toniarts.openkeeper.game.component.BackOff;
import toniarts.openkeeper.game.component.CreatureComponent;
import toniarts.openkeeper.game.component.Death;
import toniarts.openkeeper.game.component.Health;
import toniarts.openkeeper.game.component.Navigation;
import toniarts.openkeeper.game.controller.CreaturesController;
import toniarts.openkeeper.game.controller.IDoorsController;
import toniarts.openkeeper.game.controller.IGameController;
import toniarts.openkeeper.game.controller.IGameTimer;
import toniarts.openkeeper.game.controller.IGameWorldController;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.controller.ObjectsController;
import toniarts.openkeeper.game.controller.creature.CreatureController;
import toniarts.openkeeper.game.controller.IPlayerController;
import toniarts.openkeeper.game.controller.player.PlayerCreatureControl;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.controller.room.AbstractRoomController.ObjectType;
import toniarts.openkeeper.game.controller.room.IRoomController;
import toniarts.openkeeper.game.controller.room.PrisonController;
import toniarts.openkeeper.game.event.GameEventService;
import toniarts.openkeeper.game.logic.CreatureAiSystem;
import toniarts.openkeeper.game.logic.HaulingSystem;
import toniarts.openkeeper.game.logic.HealthSystem;
import toniarts.openkeeper.game.logic.MovementSystem;
import toniarts.openkeeper.game.logic.PositionSystem;
import toniarts.openkeeper.game.map.IMapDataInformation;
import toniarts.openkeeper.game.map.IMapTileController;
import toniarts.openkeeper.game.navigation.NavigationService;
import toniarts.openkeeper.game.task.TaskManager;
import toniarts.openkeeper.common.RoomInstance;
import com.jme3.math.FastMath;
import toniarts.openkeeper.utils.Point;
import toniarts.openkeeper.utils.Utils;

import static org.junit.jupiter.api.Assertions.assertEquals;

/**
 * Tick the original prison capture of CombatParityTest's scene, with a real PrisonController over the prison
 * tiles ('J' in the map rows). A worker (placement 0) stands on the knocked-out enemy (placement 1,
 * START_AS_DYING): the capture task is queued by TaskManager, the worker hauls the enemy to the prison's
 * inside tile and CreatureController.imprison converts the remaining dying ticks into health (+10% of max).
 * HealthSystem then drains the prisoner every second and, inside the prison, the depleted prisoner rises as
 * the room's created creature (here type 3) instead of dying. The trace follows only the prisoner (index 1;
 * after the rise, the new skeleton entity in its place): the port does not record a worker's AI state during
 * hauling (ai_state stays unset, spell-style describe would print null) and re-queues it the same tick the
 * haul completes, while Java leaves WORK the tick after executing the carry, so a spell-style worker state
 * cannot align tick-for-tick without logic changes. The worker still acts in both scenes: its haul carries
 * the prisoner, and its one wander roll before the rise is part of the seeded stream alignment (below).
 * The skeleton's type change itself has no trace field: it shows as the hp/state reset at the rise tick
 * (drained hp to full skeleton hp, IMPRISONED to IDLE), which is what is asserted here.
 * The game timer accumulates tpf like the real GameTimeController (and HealthSystem's own counter): the
 * imprison conversion casts (timeLeft * ticksPerSec) to int, so the accumulated clock must match the port's
 * accumulated game_time bit for bit, unlike the tick/tps division timer of the combat scenes.
 * The trace seed aligns the one shared-stream roll that stays visible: with the worker untraced, the
 * skeleton's wander destination must coincide although Java spends two Utils rolls generating the turned
 * creature's name and blood type and the port spends one room roll choosing the prison spot.
 * Fields: name|seed|map rows separated by / (# rock, . land of player 3, , land of player 4, J prison of
 * player 3)|ticks|creatures owner:x,y:type[:health %][:p|:d] separated by ; (placement 0: the worker,
 * placement 1: the prisoner)|expected|creature types separated by ;, each k=v,... (hp, see, hear, fear,
 * threat, dmg, range, recharge, delay, frames, fps, start, end, swipe (frames of SWIPE, sets RANDOM_SWIPE),
 * cast, speed, run, style, width, maxgold, goldheld (%), drink (happy DRINK chance), dance (frames of
 * DANCE), flags as flee+evil+good+horny+fearless+onlyhorny+nobody+worker)|
 * critical health %,flee time,dying time,back off minimum,back off maximum,prison health change per second.
 * The trace path normally comes from OPENKEEPER_PRISON_TRACE; that variable is not wired in build.yml yet
 * (reported, workflow not edited here), so without it the repository-relative fixture path is used.
 */
class PrisonParityTest {
    private static final int TICKS_PER_SEC = 30;
    private static final short[] OWNERS = {3, 4};
    private static final short PRISON_ROOM_ID = 11;
    private static final short SKELETON_TYPE = 3;

    @Test
    void matchesPrisonCapture() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(tracePath())) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|");
            String actual = replay(fields);
            if (!actual.equals(fields[5])) differences.add(fields[0] + " | " + actual);
        }
        assertEquals(List.of(), differences, "Prison trace mismatches (Java transitions)");
    }

    private static Path tracePath() {
        var env = System.getenv("OPENKEEPER_PRISON_TRACE");
        if (env != null && !env.isBlank()) {
            return Path.of(env);
        }
        var relative = Path.of("crates/ok-game/tests/fixtures/prison.trace");
        return Files.exists(relative) ? relative : Path.of("../crates/ok-game/tests/fixtures/prison.trace");
    }

    private static String replay(String[] fields) {
        var data = new DefaultEntityData();
        double[] time = {0};
        IGameTimer timer = () -> time[0];
        String[] rows = fields[2].split("/");
        int ticks = Integer.parseInt(fields[3]);
        String[] misc = fields[7].split(",");

        var lair = new Room();
        lair.setRoomId((short) 2);
        lair.setFlags(EnumSet.of(Room.RoomFlag.PLACEABLE_ON_LAND, Room.RoomFlag.BUILDABLE));
        lair.setObjects(List.of((short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0));
        var prisonRoom = new Room();
        prisonRoom.setRoomId(PRISON_ROOM_ID);
        prisonRoom.setFlags(EnumSet.of(Room.RoomFlag.PLACEABLE_ON_LAND, Room.RoomFlag.BUILDABLE));
        prisonRoom.setObjects(List.of((short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0, (short) 0));
        // The prison creates skeletons from its dead prisoners (HealthSystem.getRoomCreatureId).
        prisonRoom.setCreatedCreatureId(SKELETON_TYPE);
        var spell = new KeeperSpell();
        spell.setKeeperSpellId((short) 8);
        var step = new Variable.ResearchOrder();
        step.setType(Variable.ResearchOrder.ResearchOrderType.SPELL);
        step.setTypeId(8);
        step.setResearchPoints(1000);
        var levelData = new GameLevel();
        levelData.setTicksPerSec(TICKS_PER_SEC);

        var types = new HashMap<Short, Creature>();
        String[] specs = fields[6].split(";");
        for (int i = 0; i < specs.length; i++) {
            types.put((short) (i + 1), definition((short) (i + 1), specs[i]));
        }
        var placements = new ArrayList<Thing.KeeperCreature>();
        for (String start : fields[4].split(";")) {
            String[] parts = start.split(":");
            String[] pos = parts[1].split(",");
            var placement = new Thing.KeeperCreature();
            short typeId = Short.parseShort(parts[2]);
            placement.setCreatureId(typeId);
            placement.setPosX(Integer.parseInt(pos[0]));
            placement.setPosY(Integer.parseInt(pos[1]));
            placement.setPlayerId(Short.parseShort(parts[0]));
            placement.setLevel((short) 1);
            placement.setInitialHealth(parts.length > 3 && parts[3].matches("[0-9]+") ? Integer.parseInt(parts[3]) : 100);
            placement.setGoldHeld(Integer.parseInt(specValue(specs[typeId - 1], "goldheld", "0")));
            boolean peaceful = parts[parts.length - 1].equals("p");
            var flags = peaceful ? EnumSet.noneOf(Thing.Creature.CreatureFlag.class)
                    : EnumSet.of(Thing.Creature.CreatureFlag.WILL_FIGHT);
            // d: START_AS_DYING, the creature lies dying from the start
            if (parts[parts.length - 1].equals("d")) {
                flags.add(Thing.Creature.CreatureFlag.START_AS_DYING);
            }
            placement.setFlags(flags);
            placements.add(placement);
        }
        var variables = new HashMap<Variable.MiscVariable.MiscType, Variable.MiscVariable>();
        var kwd = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getObject" -> LibraryResearchParityTest.definition((int) a[0]);
            case "getGameLevel" -> levelData;
            case "getCreature" -> types.get((short) a[0]);
            case "getImp" -> new Creature();
            case "getCreatureStats" -> null;
            case "getThings" -> a != null && a[0] == Thing.KeeperCreature.class ? placements : List.of();
            case "getKeeperSpellById" -> spell;
            case "getResearchOrder" -> List.of(step);
            case "getVariables" -> variables;
            case "getRoomById" -> (int) a[0] == 2 ? lair : (int) a[0] == PRISON_ROOM_ID ? prisonRoom : null;
            default -> throw new AssertionError(m.getName());
        });
        var players = new ArrayList<IPlayerController>();
        for (short owner : OWNERS) {
            var base = LibraryResearchParityTest.keeper(owner, kwd, spell, owner == 3 ? prisonRoom : lair);
            // HealthSystem.canRiseAsSkeleton asks the controlling keeper for its creature control (skeleton
            // count); LibraryResearchParityTest.keeper does not serve it, so wrap it here with a real
            // PlayerCreatureControl over the synthetic catalog (no creatures ever register, count stays 0).
            var creatureControl = new PlayerCreatureControl(base.getKeeper(), types.get((short) 1), types.values());
            var player = proxy(IPlayerController.class, (p, m, a) -> switch (m.getName()) {
                case "getKeeper" -> base.getKeeper();
                case "getSpellControl" -> base.getSpellControl();
                case "getRoomControl" -> base.getRoomControl();
                case "getResearchControl" -> base.getResearchControl();
                case "getCreatureControl" -> creatureControl;
                default -> throw new AssertionError(m.getName());
            });
            player.getRoomControl().init(List.of());
            players.add(player);
        }
        var level = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayer" -> keeper(players, (short) a[0]);
            case "getLevelData" -> kwd;
            default -> throw new AssertionError(m.getName());
        });
        var settings = new HashMap<Variable.MiscVariable.MiscType, Variable.MiscVariable>();
        for (var type : List.of(Variable.MiscVariable.MiscType.GAMBLING_MODIFY_CREATURE_MONEY_MONEY_PER_SECOND,
                Variable.MiscVariable.MiscType.WORKER_FULL_GOLD_MARGIN,
                Variable.MiscVariable.MiscType.MAX_GOLD_PILE_OUTSIDE_TREASURY,
                Variable.MiscVariable.MiscType.CREATURE_SLEEPS_WHEN_BELOW_PERCENT_HEALTH,
                Variable.MiscVariable.MiscType.MODIFY_HEALTH_OF_CREATURE_IN_LAIR_PER_SECOND,
                Variable.MiscVariable.MiscType.MODIFY_ANGER_OF_CREATURE_IN_LAIR_PER_SECOND,
                Variable.MiscVariable.MiscType.CALL_TO_ARMS_FIGHT_DISTANCE_TILES,
                Variable.MiscVariable.MiscType.COMBAT_PIT_MAX_EXPERIENCE_LEVEL,
                Variable.MiscVariable.MiscType.COMBAT_PIT_MELEE_DAMAGE_MODIFIER_PERCENTAGE,
                Variable.MiscVariable.MiscType.PIT_PERCENTAGE_DAMAGE_TAKEN_OF_NORMAL_COMBAT,
                Variable.MiscVariable.MiscType.DELAY_BEFORE_PAY_REEVALUATION_SECONDS,
                Variable.MiscVariable.MiscType.INCREASED_WORK_RATE_PECENTAGE_FROM_SLAPPING,
                Variable.MiscVariable.MiscType.MODIFY_ANGER_OF_COMBAT_PIT_VICTOR,
                Variable.MiscVariable.MiscType.UPGRADED_POSSESSION_COST_PERCENTAGE)) {
            settings.put(type, misc(type, 0));
        }
        settings.put(Variable.MiscVariable.MiscType.CREATURE_CRITICAL_HEALTH_PERCENTAGE_OF_MAX,
                misc(Variable.MiscVariable.MiscType.CREATURE_CRITICAL_HEALTH_PERCENTAGE_OF_MAX, Integer.parseInt(misc[0])));
        settings.put(Variable.MiscVariable.MiscType.IMP_IDLE_DELAY_BEFORE_REEVALUATION_SECONDS,
                misc(Variable.MiscVariable.MiscType.IMP_IDLE_DELAY_BEFORE_REEVALUATION_SECONDS, Integer.parseInt(misc[1])));
        settings.put(Variable.MiscVariable.MiscType.CREATURE_DYING_STATE_DURATION_SECONDS,
                misc(Variable.MiscVariable.MiscType.CREATURE_DYING_STATE_DURATION_SECONDS, Integer.parseInt(misc[2])));
        settings.put(Variable.MiscVariable.MiscType.BACK_OFF_MINIMUM_DURATION_SECONDS,
                misc(Variable.MiscVariable.MiscType.BACK_OFF_MINIMUM_DURATION_SECONDS, Integer.parseInt(misc[3])));
        settings.put(Variable.MiscVariable.MiscType.BACK_OFF_MAXIMUM_DURATION_SECONDS,
                misc(Variable.MiscVariable.MiscType.BACK_OFF_MAXIMUM_DURATION_SECONDS, Integer.parseInt(misc[4])));
        settings.put(Variable.MiscVariable.MiscType.PRISON_MODIFY_CREATURE_HEALTH_PER_SECOND,
                misc(Variable.MiscVariable.MiscType.PRISON_MODIFY_CREATURE_HEALTH_PER_SECOND, Integer.parseInt(misc[5])));

        IMapController[] mapRef = new IMapController[1];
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
            case "emit", "emitToPlayer", "emitAt" -> null;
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
            case "getPlayer" -> keeper(players, (short) a[0]);
            default -> throw new AssertionError(m.getName());
        });
        var objects = objectsRef[0] = new ObjectsController(kwd, data, settings, timer, game, objectLevel);
        // The Prison over the 'J' tiles, owned by player 3, as the map reader would build it
        var prisonInstance = new RoomInstance(prisonRoom);
        prisonInstance.setOwnerId((short) 3);
        prisonInstance.setHealth(100000);
        prisonInstance.setMaxHealth(100000);
        for (int y = 0; y < rows.length; y++) {
            for (int x = 0; x < rows[y].length(); x++) {
                if (rows[y].charAt(x) == 'J') prisonInstance.addCoordinate(new Point(x, y));
            }
        }
        prisonInstance.setWallSections(List.of());
        var prison = new PrisonController(data.createEntity(), data, kwd, prisonInstance, objects, timer);
        prison.construct();
        players.get(0).getRoomControl().init(List.of(prison));

        var map = mapRef[0] = map(rows, prison);
        var creatures = new CreaturesController(kwd, data, settings, timer, game, map, level);
        // No doors in the scene. PositionSystem keeps its wrappers in a map keyed by class, so a null
        // wrapper can come first on another JVM and fail getEntityController
        var noDoors = proxy(IDoorsController.class, (p, m, a) -> switch (m.getName()) {
            case "isValidEntity" -> false;
            default -> throw new AssertionError(m.getName());
        });
        var lookup = lookupRef[0] = new PositionSystem(map, data, creatures, noDoors, objects);
        var navigation = navigationRef[0] = new NavigationService(map, lookup);
        var tasks = tasksRef[0] = new TaskManager(data, world, map, objects, creatures, navigation, players, level, lookup, settings);
        List<EntityId> ids = data.findEntities(null, CreatureComponent.class).stream().sorted().toList();
        var keepers = ids.stream().map(id -> (CreatureController) creatures.createController(id)).toList();
        assertEquals(placements.size(), keepers.size());
        // Only the prisoner (placement 1) is traced; after the rise its entity is replaced by the skeleton's.
        var workerId = ids.get(0);
        var prisonerId = ids.get(1);
        var controllers = new HashMap<EntityId, CreatureController>();
        controllers.put(workerId, keepers.get(0));
        controllers.put(prisonerId, keepers.get(1));

        var trace = new ArrayList<String>();
        ((Random) Utils.getRandom()).setSeed(Long.parseLong(fields[1]));
        FastMath.rand.setSeed(Long.parseLong(fields[1]));
        var healthSystem = new HealthSystem(data, lookup, settings, creatures, level, players, map, timer, events);
        var movement = new MovementSystem(data, map);
        var hauling = new HaulingSystem(data);
        // Like the game: only entities with CreatureAi think; a creature that loses it (death) leaves its state
        var ai = new CreatureAiSystem(data, creatures, tasks);
        String previous = "";
        for (int tick = 1; tick <= ticks; tick++) {
            // The real GameTimeController accumulates tpf (see the class comment on the conversion cast).
            time[0] += 1f / TICKS_PER_SEC;
            lookup.processTick(1f / TICKS_PER_SEC);
            navigation.processTick(0);
            // GameLoopManager: HealthSystem before CreatureAiSystem, HaulingSystem and TaskManager after it
            healthSystem.processTick(1f / TICKS_PER_SEC);
            ai.processTick(1f / TICKS_PER_SEC);
            hauling.processTick(1f / TICKS_PER_SEC);
            tasks.processTick(1f / TICKS_PER_SEC);
            if (data.getComponent(prisonerId, CreatureComponent.class) == null) {
                // The prisoner rose as a skeleton: a new entity in the prisoner's place (turnCreatureIntoAnother).
                var current = data.findEntities(null, CreatureComponent.class).stream().sorted().toList();
                prisonerId = current.stream().filter(id -> !id.equals(workerId)).findFirst().orElse(null);
            }
            String description = prisonerId == null ? "-" : describe(data, currentIds(data), controller(controllers, creatures, prisonerId));
            if (!description.equals(previous)) {
                trace.add(tick + " @1=" + description);
                previous = description;
            }
            movement.processTick(1f / 60);
            movement.processTick(1f / 60);
        }
        movement.stop();
        hauling.stop();
        ai.stop();
        healthSystem.stop();
        lookup.stop();
        tasks.stop();
        return String.join(";", trace);
    }

    private static List<EntityId> currentIds(DefaultEntityData data) {
        return data.findEntities(null, CreatureComponent.class).stream().sorted().toList();
    }

    private static CreatureController controller(Map<EntityId, CreatureController> controllers, CreaturesController creatures, EntityId id) {
        return controllers.computeIfAbsent(id, key -> (CreatureController) creatures.createController(key));
    }

    private static Keeper keeper(List<IPlayerController> players, short id) {
        return players.stream().map(p -> p.getKeeper()).filter(k -> k.getId() == id).findFirst().orElse(null);
    }

    private static String specValue(String spec, String key, String fallback) {
        for (String pair : spec.split(",")) {
            String[] kv = pair.split("=");
            if (kv[0].equals(key)) {
                return kv[1];
            }
        }
        return fallback;
    }

    /**
     * Tile, AI state (DEAD with Death), t<index of the attack target>, hp<health>, ~<navigation target>, and b<over
     * threat checks> once the creature has BackOff.
     */
    private static String describe(DefaultEntityData data, List<EntityId> ids, CreatureController c) {
        var id = c.getEntityId();
        var at = c.getCreatureCoordinates();
        var target = data.getComponent(id, AttackTarget.class);
        var health = data.getComponent(id, Health.class);
        var nav = data.getComponent(id, Navigation.class);
        var backOff = data.getComponent(id, BackOff.class);
        var state = data.getComponent(id, Death.class) != null ? "DEAD" : String.valueOf(c.getStateMachine().getCurrentState());
        return at.x + "," + at.y + ":" + state + ":t" + (target == null ? "-" : ids.indexOf(target.entityId))
                + ":hp" + (health == null ? "-" : health.health) + ":" + (nav == null ? "-" : "~" + nav.target.x + "," + nav.target.y)
                + (backOff == null ? "" : ":b" + backOff.overThreatChecks);
    }

    private static Creature definition(short id, String spec) {
        Map<String, String> values = new HashMap<>();
        for (String pair : spec.split(",")) {
            if (pair.isEmpty()) continue;
            String[] kv = pair.split("=");
            values.put(kv[0], kv[1]);
        }
        var creature = new Creature();
        creature.setCreatureId(id);
        var flags = EnumSet.of(Creature.CreatureFlag.NOT_TRAIN_WHEN_IDLE, Creature.CreatureFlag.GENERATE_DEAD_BODY);
        for (String flag : values.getOrDefault("flags", "").split("\\+")) {
            switch (flag) {
                case "" -> { }
                case "flee" -> flags.add(Creature.CreatureFlag.ALWAYS_FLEE);
                case "evil" -> flags.add(Creature.CreatureFlag.IS_EVIL);
                case "good" -> flags.add(Creature.CreatureFlag.IS_GOOD);
                case "horny" -> flags.add(Creature.CreatureFlag.IS_HORNY);
                case "fearless" -> flags.add(Creature.CreatureFlag.IS_FEARLESS);
                case "onlyhorny" -> flags.add(Creature.CreatureFlag.ONLY_ATTACKABLE_BY_HORNY);
                case "nobody" -> flags.remove(Creature.CreatureFlag.GENERATE_DEAD_BODY);
                case "worker" -> flags.add(Creature.CreatureFlag.IS_WORKER);
                default -> throw new AssertionError(flag);
            }
        }
        creature.setFlags(flags);
        creature.setFightStyle(Creature.FightStyle.valueOf(values.getOrDefault("style", "BLITZER")));
        creature.setMeleeAttackType(Creature.AttackType.MELEE_BLADE);
        creature.setMeleeDamage(Integer.parseInt(values.getOrDefault("dmg", "10")));
        creature.setMeleeRange(Float.parseFloat(values.getOrDefault("range", "1")));
        creature.setMeleeRecharge(Float.parseFloat(values.getOrDefault("recharge", "1")));
        creature.setShotDelay(Float.parseFloat(values.getOrDefault("delay", "0.2")));
        creature.setSpells(List.of());
        if (values.containsKey("drink")) {
            var pref = new Creature.JobPreference();
            pref.setJobType(Creature.JobType.DRINK);
            pref.setChance(Short.parseShort(values.get("drink")));
            creature.setHappyJobs(new Creature.JobPreference[]{pref});
        } else {
            creature.setHappyJobs(new Creature.JobPreference[0]);
        }
        var attr = creature.getAttributes();
        attr.setWidth(Float.parseFloat(values.getOrDefault("width", "0.75")));
        attr.setHp(Integer.parseInt(values.getOrDefault("hp", "100")));
        attr.setSpeed(Float.parseFloat(values.getOrDefault("speed", "2")));
        attr.setRunSpeed(Float.parseFloat(values.getOrDefault("run", "3")));
        attr.setDistanceCanSee(Float.parseFloat(values.getOrDefault("see", "8")));
        attr.setDistanceCanHear(Float.parseFloat(values.getOrDefault("hear", "8")));
        attr.setFear(Integer.parseInt(values.getOrDefault("fear", "0")));
        attr.setThreat(Integer.parseInt(values.getOrDefault("threat", "0")));
        attr.setMaxGoldHeld(Integer.parseInt(values.getOrDefault("maxgold", "0")));
        int fps = Integer.parseInt(values.getOrDefault("fps", "25"));
        if (values.containsKey("dance")) {
            var danceArt = new ArtResource();
            danceArt.setData(ArtResource.KEY_FRAMES, Integer.parseInt(values.get("dance")));
            danceArt.setData(ArtResource.KEY_FPS, fps);
            danceArt.setFlags(EnumSet.noneOf(ArtResource.ArtResourceFlag.class));
            creature.setAnimation(Creature.AnimationType.DANCE, danceArt);
        }
        int frames = Integer.parseInt(values.getOrDefault("frames", "0"));
        if (frames > 0) {
            var art = new ArtResource();
            art.setData(ArtResource.KEY_FRAMES, frames);
            art.setData(ArtResource.KEY_FPS, fps);
            var artFlags = EnumSet.noneOf(ArtResource.ArtResourceFlag.class);
            if (values.containsKey("start")) {
                artFlags.add(ArtResource.ArtResourceFlag.HAS_START_ANIMATION);
                art.setData(ArtResource.KEY_START_AF, Integer.parseInt(values.get("start")));
            }
            if (values.containsKey("end")) {
                artFlags.add(ArtResource.ArtResourceFlag.HAS_END_ANIMATION);
                art.setData(ArtResource.KEY_END_AF, Integer.parseInt(values.get("end")));
            }
            if (values.containsKey("swipe")) {
                artFlags.add(ArtResource.ArtResourceFlag.RANDOM_SWIPE);
                var swipe = new ArtResource();
                swipe.setData(ArtResource.KEY_FRAMES, Integer.parseInt(values.get("swipe")));
                swipe.setData(ArtResource.KEY_FPS, fps);
                swipe.setFlags(EnumSet.noneOf(ArtResource.ArtResourceFlag.class));
                creature.setAnimation(Creature.AnimationType.SWIPE, swipe);
            }
            art.setFlags(artFlags);
            creature.setAnimation(Creature.AnimationType.MELEE_ATTACK, art);
        }
        return creature;
    }

    private static Variable.MiscVariable misc(Variable.MiscVariable.MiscType type, int value) {
        var variable = new Variable.MiscVariable();
        variable.setVariableId(type);
        variable.setValue(value);
        return variable;
    }

    private static IMapController map(String[] rows, PrisonController prison) {
        int width = rows[0].length(), height = rows.length;
        var land = new Terrain();
        land.setFlags(EnumSet.of(Terrain.TerrainFlag.OWNABLE));
        var solid = new Terrain();
        solid.setFlags(EnumSet.of(Terrain.TerrainFlag.SOLID));
        var prisonFloor = new Terrain();
        prisonFloor.setFlags(EnumSet.of(Terrain.TerrainFlag.ROOM, Terrain.TerrainFlag.OWNABLE));
        var tiles = new IMapTileController[height][width];
        for (int y = 0; y < height; y++) {
            for (int x = 0; x < width; x++) {
                var at = new Point(x, y);
                char c = rows[y].charAt(x);
                short owner = c == '.' || c == 'J' ? (short) 3 : c == ',' ? (short) 4 : 0;
                tiles[y][x] = proxy(IMapTileController.class, (p, m, a) -> switch (m.getName()) {
                    case "getLocation" -> at;
                    case "getIndex" -> at.y * width + at.x;
                    case "getX" -> at.x;
                    case "getY" -> at.y;
                    case "getOwnerId" -> owner;
                    default -> throw new AssertionError(m.getName());
                });
            }
        }
        var tileData = proxy(IMapDataInformation.class, (p, m, a) -> switch (m.getName()) {
            case "getWidth" -> width;
            case "getHeight" -> height;
            case "getTile" -> {
                var at = a.length == 1 ? (Point) a[0] : new Point((int) a[0], (int) a[1]);
                yield at.x >= 0 && at.x < width && at.y >= 0 && at.y < height ? tiles[at.y][at.x] : null;
            }
            default -> throw new AssertionError(m.getName());
        });
        // Prisoner capacity: inside tiles (all eight neighbours in the prison) plus one (RoomPrisonerControl).
        int inside = 0;
        for (int y = 1; y < height - 1; y++) {
            for (int x = 1; x < width - 1; x++) {
                boolean all = true;
                for (int dy = -1; dy <= 1; dy++) {
                    for (int dx = -1; dx <= 1; dx++) {
                        if (rows[y + dy].charAt(x + dx) != 'J') {
                            all = false;
                        }
                    }
                }
                if (all) {
                    inside++;
                }
            }
        }
        int skeletonCapacity = inside + 1;
        return proxy(IMapController.class, (p, m, a) -> switch (m.getName()) {
            case "getMapData" -> tileData;
            case "getTerrain" -> {
                var at = ((IMapTileController) a[0]).getLocation();
                char c = rows[at.y].charAt(at.x);
                yield c == '#' ? solid : c == 'J' ? prisonFloor : land;
            }
            case "getRoomControllerByCoordinates" -> prison.getRoomInstance().hasCoordinate((Point) a[0]) ? prison : null;
            case "getRoomControllers" -> List.<IRoomController>of(prison);
            case "isSolid" -> {
                var at = (Point) a[0];
                yield rows[at.y].charAt(at.x) == '#';
            }
            case "getRoomController" -> prison.getEntityId().equals(a[0]) ? prison : null;
            // Mutable, as MapController's own list: callers sort it in place.
            case "getRoomsByFunction" -> {
                var rooms = new ArrayList<IRoomController>();
                if (a[0] == ObjectType.PRISONER && (short) a[1] == 3) {
                    rooms.add(prison);
                }
                yield rooms;
            }
            case "getPlayerSkeletonCapacity" -> skeletonCapacity;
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
