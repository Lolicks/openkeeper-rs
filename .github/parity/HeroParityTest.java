package toniarts.openkeeper.tools.convert.map;

import com.jme3.math.Vector2f;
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
import toniarts.openkeeper.game.controller.creature.PartyType;
import toniarts.openkeeper.game.controller.IPlayerController;
import toniarts.openkeeper.game.data.ActionPoint;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.controller.room.IRoomController;
import toniarts.openkeeper.game.event.GameEventService;
import toniarts.openkeeper.game.logic.CreatureAiSystem;
import toniarts.openkeeper.game.logic.HealthSystem;
import toniarts.openkeeper.game.logic.MovementSystem;
import toniarts.openkeeper.game.logic.PositionSystem;
import toniarts.openkeeper.game.map.IMapDataInformation;
import toniarts.openkeeper.game.map.IMapTileController;
import toniarts.openkeeper.game.navigation.NavigationService;
import toniarts.openkeeper.game.task.TaskManager;
import com.jme3.math.FastMath;
import toniarts.openkeeper.utils.Point;
import toniarts.openkeeper.utils.Utils;

import static org.junit.jupiter.api.Assertions.assertEquals;

/**
 * Tick the original hero party of SpellParityTest's scene: a party of a leader (SEND_TO_ACTION_POINT to action
 * point 7) and a follower, spawned with CreaturesController.spawnHeroParty at the spawn action point 9 as a
 * CREATE_HERO_PARTY trigger does. The leader walks to action point 7 ('A' in the map rows), mills about there
 * for its wait delay, then continues to its next waypoint 8 ('B'); the follower stays in FOLLOW around the
 * leader. Both walk at the party speed (the slowest member, from the type specs).
 * Fields: name|seed|map rows separated by / (# rock, . land of player 3, , land of player 4, S spawn action
 * point 9, A action point 7, B action point 8)|ticks|spawn sx,sy:leader type-follower type|expected|
 * creature types separated by ;, each k=v,... (hp, see, hear, fear, threat, dmg, range, recharge, delay,
 * frames, fps, start, end, swipe, speed, run, style, flags as flee+evil+good+horny+fearless+onlyhorny+nobody)|
 * critical health %,flee time,dying time,back off minimum,back off maximum,action point 7 wait delay in ticks.
 */
class HeroParityTest {
    private static final int TICKS_PER_SEC = 30;
    private static final short[] OWNERS = {3, 4};
    private static final short PARTY_ID = 1;
    private static final short SPAWN_ACTION_POINT_ID = 9;
    private static final short FIRST_ACTION_POINT_ID = 7;
    private static final short SECOND_ACTION_POINT_ID = 8;

    @Test
    void matchesHeroPartyChain() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(tracePath())) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|");
            String actual = replay(fields);
            if (!actual.equals(fields[5])) differences.add(fields[0] + " | " + actual);
        }
        assertEquals(List.of(), differences, "Hero trace mismatches (Java transitions)");
    }

    // The workflow env (OPENKEEPER_HERO_TRACE) is not added yet (see report); fall back to the fixture in the
    // checkout so the trace can be generated and checked before the env lands. The env wins when present.
    private static Path tracePath() {
        String env = System.getenv("OPENKEEPER_HERO_TRACE");
        if (env != null && !env.isBlank()) {
            return Path.of(env);
        }
        for (Path dir = Path.of(System.getProperty("user.dir")).toAbsolutePath(); dir != null; dir = dir.getParent()) {
            Path candidate = dir.resolve("crates/ok-game/tests/fixtures/hero.trace");
            if (Files.exists(candidate)) {
                return candidate;
            }
        }
        return Path.of("crates/ok-game/tests/fixtures/hero.trace");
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
        // The party: leader (SEND_TO_ACTION_POINT to 7) and follower, spawned at the spawn tile
        String[] spawnParts = fields[4].split(":");
        String[] spawnPos = spawnParts[0].split(",");
        int spawnX = Integer.parseInt(spawnPos[0]), spawnY = Integer.parseInt(spawnPos[1]);
        String[] memberTypes = spawnParts[1].split("-");
        short leaderType = Short.parseShort(memberTypes[0]), followerType = Short.parseShort(memberTypes[1]);
        var leaderThing = new Thing.GoodCreature();
        leaderThing.setCreatureId(leaderType);
        leaderThing.setPosX(spawnX);
        leaderThing.setPosY(spawnY);
        leaderThing.setLevel((short) 1);
        leaderThing.setInitialHealth(100);
        leaderThing.setFlags(EnumSet.of(Thing.Creature.CreatureFlag.WILL_FIGHT, Thing.Creature.CreatureFlag.LEADER));
        leaderThing.setFlags2(EnumSet.noneOf(Thing.Creature.CreatureFlag2.class));
        leaderThing.setObjective(Thing.HeroParty.Objective.SEND_TO_ACTION_POINT);
        leaderThing.setObjectiveTargetActionPointId(FIRST_ACTION_POINT_ID);
        var followerThing = new Thing.GoodCreature();
        followerThing.setCreatureId(followerType);
        followerThing.setPosX(spawnX);
        followerThing.setPosY(spawnY);
        followerThing.setLevel((short) 1);
        followerThing.setInitialHealth(100);
        followerThing.setFlags(EnumSet.of(Thing.Creature.CreatureFlag.WILL_FIGHT, Thing.Creature.CreatureFlag.FOLLOWER));
        followerThing.setFlags2(EnumSet.noneOf(Thing.Creature.CreatureFlag2.class));
        followerThing.setObjective(Thing.HeroParty.Objective.NONE);
        followerThing.setObjectiveTargetActionPointId(0);
        var party = new Thing.HeroParty();
        party.setId(PARTY_ID);
        party.setTriggerId(0);
        party.setHeroPartyMembers(List.of(leaderThing, followerThing));

        // Action points over the single 'S', 'A' and 'B' tiles: 7 waits, then chains to 8, then nowhere
        Point spawnTile = find(rows, 'S'), firstTile = find(rows, 'A'), secondTile = find(rows, 'B');
        int firstWait = misc.length > 5 ? Integer.parseInt(misc[5]) : 0;
        var spawnPoint = new ActionPoint(actionPoint(SPAWN_ACTION_POINT_ID, spawnTile, 0, (short) 0));
        var firstPoint = new ActionPoint(actionPoint(FIRST_ACTION_POINT_ID, firstTile, firstWait, SECOND_ACTION_POINT_ID));
        var secondPoint = new ActionPoint(actionPoint(SECOND_ACTION_POINT_ID, secondTile, 0, (short) 0));
        var actionPoints = List.of(spawnPoint, firstPoint, secondPoint);
        var actionPointsById = new HashMap<Integer, ActionPoint>();
        for (var point : actionPoints) {
            actionPointsById.put(point.getId(), point);
        }

        var variables = new HashMap<Variable.MiscVariable.MiscType, Variable.MiscVariable>();
        var kwd = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getObject" -> LibraryResearchParityTest.definition((int) a[0]);
            case "getGameLevel" -> levelData;
            case "getCreature" -> types.get((short) a[0]);
            case "getImp" -> new Creature();
            case "getCreatureStats" -> null;
            case "getThings" -> a != null && a[0] == Thing.HeroParty.class ? List.of(party) : List.of();
            case "getKeeperSpellById" -> spell;
            case "getResearchOrder" -> List.of(step);
            case "getVariables" -> variables;
            case "getRoomById" -> (int) a[0] == 2 ? lair : null;
            default -> throw new AssertionError(m.getName());
        });
        var players = new ArrayList<IPlayerController>();
        for (short owner : OWNERS) {
            var player = LibraryResearchParityTest.keeper(owner, kwd, spell, lair);
            player.getRoomControl().init(List.of());
            players.add(player);
        }
        var level = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayer" -> keeper(players, (short) a[0]);
            case "getLevelData" -> kwd;
            case "getActionPoint" -> actionPointsById.get((Integer) a[0]);
            case "getActionPoints" -> actionPoints;
            default -> throw new AssertionError(m.getName());
        });
        var settings = new HashMap<Variable.MiscVariable.MiscType, Variable.MiscVariable>();
        for (var type : List.of(Variable.MiscVariable.MiscType.GAMBLING_MODIFY_CREATURE_MONEY_MONEY_PER_SECOND,
                Variable.MiscVariable.MiscType.WORKER_FULL_GOLD_MARGIN,
                Variable.MiscVariable.MiscType.MAX_GOLD_PILE_OUTSIDE_TREASURY,
                Variable.MiscVariable.MiscType.CREATURE_SLEEPS_WHEN_BELOW_PERCENT_HEALTH,
                Variable.MiscVariable.MiscType.PRISON_MODIFY_CREATURE_HEALTH_PER_SECOND,
                Variable.MiscVariable.MiscType.MODIFY_HEALTH_OF_CREATURE_IN_LAIR_PER_SECOND,
                Variable.MiscVariable.MiscType.MODIFY_ANGER_OF_CREATURE_IN_LAIR_PER_SECOND,
                Variable.MiscVariable.MiscType.CALL_TO_ARMS_FIGHT_DISTANCE_TILES,
                Variable.MiscVariable.MiscType.DELAY_BEFORE_PAY_REEVALUATION_SECONDS,
                Variable.MiscVariable.MiscType.INCREASED_WORK_RATE_PECENTAGE_FROM_SLAPPING,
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
        var map = mapRef[0] = map(rows);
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
        // As a CREATE_HERO_PARTY trigger does: the whole party spawns at the spawn action point's centre
        creatures.spawnHeroParty(PARTY_ID, PartyType.NONE, new Vector2f(spawnTile.x, spawnTile.y));
        List<EntityId> ids = data.findEntities(null, CreatureComponent.class).stream().sorted().toList();
        var keepers = ids.stream().map(id -> (CreatureController) creatures.createController(id)).toList();
        assertEquals(2, keepers.size());

        var trace = new ArrayList<String>();
        ((Random) Utils.getRandom()).setSeed(Long.parseLong(fields[1]));
        FastMath.rand.setSeed(Long.parseLong(fields[1]));
        var healthSystem = new HealthSystem(data, lookup, settings, creatures, level, players, map, timer, events);
        var movement = new MovementSystem(data, map);
        // Like the game: only entities with CreatureAi think; a creature that loses it (death) leaves its state
        var ai = new CreatureAiSystem(data, creatures, tasks);
        var descriptions = new HashMap<Integer, String>();
        for (int tick = 1; tick <= ticks; tick++) {
            time[0] = (double) tick / TICKS_PER_SEC;
            lookup.processTick(1f / TICKS_PER_SEC);
            navigation.processTick(0);
            // GameLoopManager: HealthSystem before CreatureAiSystem
            healthSystem.processTick(1f / TICKS_PER_SEC);
            ai.processTick(1f / TICKS_PER_SEC);
            for (int i = 0; i < keepers.size(); i++) {
                String description = describe(data, ids, keepers.get(i));
                if (!description.equals(descriptions.put(i, description))) {
                    trace.add(tick + " @" + i + "=" + description);
                }
            }
            movement.processTick(1f / 60);
            movement.processTick(1f / 60);
        }
        movement.stop();
        ai.stop();
        healthSystem.stop();
        lookup.stop();
        tasks.stop();
        return String.join(";", trace);
    }

    private static Point find(String[] rows, char tile) {
        for (int y = 0; y < rows.length; y++) {
            for (int x = 0; x < rows[y].length(); x++) {
                if (rows[y].charAt(x) == tile) {
                    return new Point(x, y);
                }
            }
        }
        throw new AssertionError("no tile '" + tile + "' in the map");
    }

    private static Thing.ActionPoint actionPoint(short id, Point at, int waitDelay, short nextWaypointId) {
        var point = new Thing.ActionPoint();
        point.setId(id);
        point.setStartX(at.x);
        point.setStartY(at.y);
        point.setEndX(at.x);
        point.setEndY(at.y);
        point.setWaitDelay(waitDelay);
        point.setNextWaypointId(nextWaypointId);
        point.setFlags(EnumSet.noneOf(Thing.ActionPoint.ActionPointFlag.class));
        point.setName("Action point " + id);
        return point;
    }

    private static Keeper keeper(List<IPlayerController> players, short id) {
        return players.stream().map(p -> p.getKeeper()).filter(k -> k.getId() == id).findFirst().orElse(null);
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
        creature.setHappyJobs(new Creature.JobPreference[0]);
        var attr = creature.getAttributes();
        attr.setWidth(0.75f);
        attr.setHp(Integer.parseInt(values.getOrDefault("hp", "100")));
        attr.setSpeed(Float.parseFloat(values.getOrDefault("speed", "2")));
        attr.setRunSpeed(Float.parseFloat(values.getOrDefault("run", "3")));
        attr.setDistanceCanSee(Float.parseFloat(values.getOrDefault("see", "8")));
        attr.setDistanceCanHear(Float.parseFloat(values.getOrDefault("hear", "8")));
        attr.setFear(Integer.parseInt(values.getOrDefault("fear", "0")));
        attr.setThreat(Integer.parseInt(values.getOrDefault("threat", "0")));
        int frames = Integer.parseInt(values.getOrDefault("frames", "0"));
        if (frames > 0) {
            var art = new ArtResource();
            art.setData(ArtResource.KEY_FRAMES, frames);
            art.setData(ArtResource.KEY_FPS, Integer.parseInt(values.getOrDefault("fps", "25")));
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
                swipe.setData(ArtResource.KEY_FPS, Integer.parseInt(values.getOrDefault("fps", "25")));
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

    private static IMapController map(String[] rows) {
        int width = rows[0].length(), height = rows.length;
        var land = new Terrain();
        land.setFlags(EnumSet.of(Terrain.TerrainFlag.OWNABLE));
        var solid = new Terrain();
        solid.setFlags(EnumSet.of(Terrain.TerrainFlag.SOLID));
        var tiles = new IMapTileController[height][width];
        for (int y = 0; y < height; y++) {
            for (int x = 0; x < width; x++) {
                var at = new Point(x, y);
                char c = rows[y].charAt(x);
                short owner = c == '#' ? 0 : c == ',' ? (short) 4 : 3;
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
        return proxy(IMapController.class, (p, m, a) -> switch (m.getName()) {
            case "getMapData" -> tileData;
            case "getTerrain" -> {
                var at = ((IMapTileController) a[0]).getLocation();
                yield rows[at.y].charAt(at.x) == '#' ? solid : land;
            }
            case "getRoomControllerByCoordinates" -> null;
            case "getRoomControllers" -> List.<IRoomController>of();
            case "isSolid" -> {
                var at = (Point) a[0];
                yield rows[at.y].charAt(at.x) == '#';
            }
            case "getRoomController" -> null;
            case "getRoomsByFunction" -> List.of();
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
