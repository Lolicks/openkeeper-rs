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
import toniarts.openkeeper.game.controller.ShotsController;
import toniarts.openkeeper.game.controller.creature.CreatureController;
import toniarts.openkeeper.game.controller.IPlayerController;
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
 * Tick the original spell casts of creatures that are not workers, on the scene and loop of CombatParityTest
 * (lookup, navigation, HealthSystem, CreatureAiSystem, movement), with the real ShotsController the creature
 * controllers receive from the game world. A SUPPORT caster in FIGHT casts a support spell for its own badly hurt
 * fighters first (castSupportSpell), and outside melee range its ready attack spell (executeAttack); the cast
 * lasts one CAST_SPELL animation and its shot leaves after the spell slot's shot delay. The catalog is synthetic
 * and fixed here: spell 1 attacks (range 4, recharge 2s, shot 1, data 1 = 15) and spell 2 heals (range 4,
 * recharge 8s, shot 2, data 1 = 30, AlternativeShot.HEAL). Both shots have speed 0, so fireShot does not fly them:
 * the attack shot is refused by createShot for a creature shooter and releaseCastShot sets its damage itself,
 * while the heal shot (MODIFY_HEALTH, own creatures) is processed by createShot. HealthSystem applies the
 * damage or healing on the next tick, as in the game.
 * Fields: name|seed|map rows separated by / (# rock, . land of player 3, , land of player 4)|ticks|
 * creatures owner:x,y:type[:health %][:p|:d] separated by ; (p: placed without WILL_FIGHT, Peaceful; d: START_AS_DYING)|expected|
 * creature types separated by ;, each k=v,... (hp, see, hear, fear, threat, dmg, range, recharge, delay, frames, fps,
 * start, end, swipe (frames of SWIPE, sets RANDOM_SWIPE), cast (frames of CAST_SPELL), spells (catalog ids separated
 * by +, available from level 1), sdelay (the spell slots' shot delay), speed, run, style,
 * flags as flee+evil+good+horny+fearless+onlyhorny+nobody)|
 * critical health %,flee time,dying time,back off minimum,back off maximum.
 */
class SpellParityTest {
    private static final int TICKS_PER_SEC = 30;
    private static final short[] OWNERS = {3, 4};

    @Test
    void matchesSpellCasts() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_SPELL_TRACE")))) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|");
            String actual = replay(fields);
            if (!actual.equals(fields[5])) differences.add(fields[0] + " | " + actual);
        }
        assertEquals(List.of(), differences, "Spell trace mismatches (Java transitions)");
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
        var attackSpell = creatureSpell((short) 1,
                EnumSet.of(CreatureSpell.CreatureSpellFlag.IS_ATTACKING), CreatureSpell.AlternativeShot.NONE, (short) 1, 15);
        attackSpell.setRange(4);
        attackSpell.setRechargeTime(2);
        attackSpell.setCombatPoints(10);
        var healSpell = creatureSpell((short) 2,
                EnumSet.of(CreatureSpell.CreatureSpellFlag.CREATURE, CreatureSpell.CreatureSpellFlag.CAST_ON_OTHERS),
                CreatureSpell.AlternativeShot.HEAL, (short) 2, 30);
        healSpell.setRange(4);
        healSpell.setRechargeTime(8);
        var attackShot = shot((short) 1, Shot.ProcessType.NONE, Shot.CollideType.ENEMY_CREATURES, Shot.DamageType.HIT_THING);
        var healShot = shot((short) 2, Shot.ProcessType.MODIFY_HEALTH, Shot.CollideType.OWN_CREATURES, Shot.DamageType.NONE);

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
            placement.setCreatureId(Short.parseShort(parts[2]));
            placement.setPosX(Integer.parseInt(pos[0]));
            placement.setPosY(Integer.parseInt(pos[1]));
            placement.setPlayerId(Short.parseShort(parts[0]));
            placement.setLevel((short) 1);
            placement.setInitialHealth(parts.length > 3 && parts[3].matches("[0-9]+") ? Integer.parseInt(parts[3]) : 100);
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
            case "getCreatureSpellById" -> (short) a[0] == 1 ? attackSpell : healSpell;
            case "getShotById" -> (short) a[0] == 1 ? attackShot : healShot;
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

        IMapController[] mapRef = new IMapController[1];
        ObjectsController[] objectsRef = new ObjectsController[1];
        ShotsController[] shotsRef = new ShotsController[1];
        NavigationService[] navigationRef = new NavigationService[1];
        TaskManager[] tasksRef = new TaskManager[1];
        PositionSystem[] lookupRef = new PositionSystem[1];
        var world = proxy(IGameWorldController.class, (p, m, a) -> switch (m.getName()) {
            case "getMapController" -> mapRef[0];
            case "addListener" -> null;
            case "getObjectsController" -> objectsRef[0];
            case "getShotsController" -> shotsRef[0];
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
        shotsRef[0] = new ShotsController(kwd, data, settings, timer, game, map, level, objects, creatures, events);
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
        var spells = new ArrayList<Creature.Spell>();
        float spellDelay = Float.parseFloat(values.getOrDefault("sdelay", "0.5"));
        for (String spellId : values.getOrDefault("spells", "").split("\\+")) {
            if (spellId.isEmpty()) continue;
            var spell = new Creature.Spell();
            spell.setCreatureSpellId(Short.parseShort(spellId));
            spell.setLevelAvailable((short) 1);
            spell.setShotDelay(spellDelay);
            spell.setShotOffset(0, 0, 0);
            spells.add(spell);
        }
        creature.setSpells(spells);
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
        if (values.containsKey("cast")) {
            var castArt = new ArtResource();
            castArt.setData(ArtResource.KEY_FRAMES, Integer.parseInt(values.get("cast")));
            castArt.setData(ArtResource.KEY_FPS, Integer.parseInt(values.getOrDefault("fps", "25")));
            castArt.setFlags(EnumSet.noneOf(ArtResource.ArtResourceFlag.class));
            creature.setAnimation(Creature.AnimationType.CAST_SPELL, castArt);
        }
        return creature;
    }

    private static CreatureSpell creatureSpell(short id, EnumSet<CreatureSpell.CreatureSpellFlag> flags,
            CreatureSpell.AlternativeShot alternativeShot, short shotTypeId, int shotData1) {
        var spell = new CreatureSpell();
        spell.setCreatureSpellId(id);
        spell.setName("Creature spell " + id);
        spell.setFlags(flags);
        spell.setAlternativeShot(alternativeShot);
        spell.setShotTypeId(shotTypeId);
        spell.setShotData1(shotData1);
        spell.setShotData2(0);
        return spell;
    }

    private static Shot shot(short id, Shot.ProcessType processType, Shot.CollideType collideType, Shot.DamageType damageType) {
        var shot = new Shot();
        shot.setShotId(id);
        shot.setName("Shot " + id);
        shot.setProcessType(processType);
        shot.setCollideType(collideType);
        shot.setDamageType(damageType);
        shot.setSpeed(0);
        shot.setHealth(1);
        shot.setShotProcessFlags(EnumSet.noneOf(Shot.ShotProcessFlag.class));
        shot.setFlags(EnumSet.noneOf(Shot.ShotFlag.class));
        return shot;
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
                short owner = c == '.' ? (short) 3 : c == ',' ? (short) 4 : 0;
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
