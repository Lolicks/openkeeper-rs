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
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.component.AttackTarget;
import toniarts.openkeeper.game.component.CombatPitFighter;
import toniarts.openkeeper.game.component.CreatureAi;
import toniarts.openkeeper.game.component.CreatureComponent;
import toniarts.openkeeper.game.component.CreatureExperience;
import toniarts.openkeeper.game.component.CreatureMeleeAttack;
import toniarts.openkeeper.game.component.Gold;
import toniarts.openkeeper.game.component.Health;
import toniarts.openkeeper.game.component.Navigation;
import toniarts.openkeeper.game.component.Senses;
import toniarts.openkeeper.game.component.Threat;
import toniarts.openkeeper.game.component.TaskComponent;
import toniarts.openkeeper.game.controller.CreaturesController;
import toniarts.openkeeper.game.controller.IGameController;
import toniarts.openkeeper.game.controller.IGameTimer;
import toniarts.openkeeper.game.controller.IGameWorldController;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.controller.IPlayerController;
import toniarts.openkeeper.game.controller.creature.CreatureController;
import toniarts.openkeeper.game.controller.creature.CreatureState;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.event.GameEventService;
import toniarts.openkeeper.game.logic.CreatureExperienceSystem;
import toniarts.openkeeper.game.map.IMapDataInformation;
import toniarts.openkeeper.game.map.IMapTileController;
import toniarts.openkeeper.game.task.TaskType;
import toniarts.openkeeper.utils.Point;

import static org.junit.jupiter.api.Assertions.assertEquals;

/**
 * Tick the original experience system: working once a second, fighting every tick, training, the loss of experience,
 * level ups and the level-scaled attributes. The creatures are created by the real CreaturesController, only the
 * states, tasks and targets are set directly, since the full AI is not part of this scene.
 * Fields: name|ticks|creatures|types|levels|misc|expected.
 * Creatures: x:y:type:level:state:task:target:experience:health%:pit, separated by ;. Task is -, DIG_TILE,
 * GO_TO_LOCATION, TRAIN (started) or TRAIN_WALK (not started). Target is a creature index or -.
 * Types: k=v,... (worker, good, evil, imp, hp, height, expnext, expsec, train, research, manufacture, decompose,
 * pay, maxgold, hunger, mana, torture, possess, hear, melee, recharge), separated by ;.
 * Levels: level:stat=percent,... with stat in hp,height,fear,threat,melee,pay,maxgold,hunger,mana,next,sec,train,
 * research,manufacture,decompose,torture,possess,ownland,hear,recharge, separated by ;. - means no level data.
 * Misc: imp experience gain, training max level, combat pit max level, experience loss per tick.
 */
class ExperienceParityTest {
    private static final int TICKS_PER_SEC = 30;
    private static final short OWNER = 3;
    private static final String[] ROWS = {"..........", "..........", ".........."};

    @Test
    void matchesExperience() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_EXPERIENCE_TRACE")))) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|", -1);
            String actual = replay(fields);
            if (!actual.equals(fields[6])) {
                differences.add(fields[0] + " | " + actual);
                System.out.println("EXPERIENCE_ACTUAL " + fields[0] + "|" + actual);
            }
        }
        assertEquals(List.of(), differences, "Experience trace mismatches (Java transitions)");
    }

    private static String replay(String[] fields) {
        var data = new DefaultEntityData();
        double[] time = {0};
        IGameTimer timer = () -> time[0];
        int ticks = Integer.parseInt(fields[1]);

        var levelData = new GameLevel();
        levelData.setTicksPerSec(TICKS_PER_SEC);

        var types = new HashMap<Short, Creature>();
        String[] specs = fields[3].split(";");
        for (int i = 0; i < specs.length; i++) {
            types.put((short) (i + 1), definition((short) (i + 1), specs[i]));
        }

        var placements = new ArrayList<Thing.KeeperCreature>();
        String[] starts = fields[2].split(";");
        for (String start : starts) {
            String[] parts = start.split(":", -1);
            var placement = new Thing.KeeperCreature();
            placement.setCreatureId(Short.parseShort(parts[2]));
            placement.setPosX(Integer.parseInt(parts[0]));
            placement.setPosY(Integer.parseInt(parts[1]));
            placement.setPlayerId(OWNER);
            placement.setLevel(Short.parseShort(parts[3]));
            placement.setInitialHealth(Integer.parseInt(parts[8]));
            placement.setFlags(EnumSet.of(Thing.Creature.CreatureFlag.WILL_FIGHT));
            placements.add(placement);
        }

        var levels = levelStats(fields[4]);
        var settings = new HashMap<Variable.MiscVariable.MiscType, Variable.MiscVariable>();
        String[] misc = fields[5].split(",");
        settings.put(Variable.MiscVariable.MiscType.IMP_EXPERIENCE_GAIN_PER_SECOND,
                misc(Variable.MiscVariable.MiscType.IMP_EXPERIENCE_GAIN_PER_SECOND, Integer.parseInt(misc[0])));
        settings.put(Variable.MiscVariable.MiscType.TRAINING_ROOM_MAX_EXPERIENCE_LEVEL,
                misc(Variable.MiscVariable.MiscType.TRAINING_ROOM_MAX_EXPERIENCE_LEVEL, Integer.parseInt(misc[1])));
        settings.put(Variable.MiscVariable.MiscType.COMBAT_PIT_MAX_EXPERIENCE_LEVEL,
                misc(Variable.MiscVariable.MiscType.COMBAT_PIT_MAX_EXPERIENCE_LEVEL, Integer.parseInt(misc[2])));
        settings.put(Variable.MiscVariable.MiscType.E_P_LOSS_SECOND_WHILE_NOT_TRAINING,
                misc(Variable.MiscVariable.MiscType.E_P_LOSS_SECOND_WHILE_NOT_TRAINING, Integer.parseInt(misc[3])));

        var kwd = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getGameLevel" -> levelData;
            case "getCreature" -> types.get((short) a[0]);
            case "getImp" -> types.values().stream().filter(c -> c.getFlags().contains(Creature.CreatureFlag.IS_WORKER)
                    && c.getFlags().contains(Creature.CreatureFlag.IS_EVIL)).findFirst().orElse(new Creature());
            case "getCreatureStats" -> levels.get((int) a[0]);
            case "getThings" -> a != null && a[0] == Thing.KeeperCreature.class ? placements : List.of();
            case "getVariables" -> settings;
            case "getCreatureSpellById" -> null;
            case "getKeeperSpellById" -> null;
            default -> throw new AssertionError(m.getName());
        });

        var keeper = new Keeper(false, OWNER);
        var level = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayer" -> (short) a[0] == OWNER ? keeper : null;
            case "getLevelData" -> kwd;
            default -> throw new AssertionError(m.getName());
        });

        IMapController[] mapRef = new IMapController[1];
        var world = proxy(IGameWorldController.class, (p, m, a) -> switch (m.getName()) {
            case "getMapController" -> mapRef[0];
            case "addListener" -> null;
            default -> throw new AssertionError(m.getName());
        });
        var events = proxy(GameEventService.class, (p, m, a) -> switch (m.getName()) {
            case "emit", "emitToPlayer", "emitAt" -> null;
            default -> throw new AssertionError(m.getName());
        });
        var game = proxy(IGameController.class, (p, m, a) -> switch (m.getName()) {
            case "getGameWorldController" -> world;
            case "getGameEventService" -> events;
            default -> throw new AssertionError(m.getName());
        });
        var map = mapRef[0] = map(ROWS);
        var creatures = new CreaturesController(kwd, data, settings, timer, game, map, level);
        List<EntityId> ids = data.findEntities(null, CreatureComponent.class).stream().sorted().toList();
        assertEquals(placements.size(), ids.size());

        for (int i = 0; i < ids.size(); i++) {
            String[] parts = starts[i].split(":", -1);
            EntityId id = ids.get(i);
            data.setComponent(id, new CreatureAi(time[0], state(parts[4]), Short.parseShort(parts[2])));
            if (!parts[5].equals("-")) {
                boolean started = parts[5].equals("TRAIN") || parts[5].equals("DIG_TILE")
                        || parts[5].equals("GO_TO_LOCATION");
                var taskType = parts[5].equals("TRAIN") || parts[5].equals("TRAIN_WALK")
                        ? TaskType.TRAIN : TaskType.valueOf(parts[5]);
                data.setComponent(id, new TaskComponent(0, null, null, taskType, 0f, started));
            }
            var experience = new CreatureExperience(data.getComponent(id, CreatureExperience.class));
            experience.experience = Integer.parseInt(parts[7]);
            data.setComponent(id, experience);
            if (!parts[6].equals("-")) {
                data.setComponent(id, new AttackTarget(ids.get(Integer.parseInt(parts[6]))));
            }
            if (parts[9].equals("1")) {
                data.setComponent(id, new CombatPitFighter());
            }
            if (parts.length > 10 && parts[10].equals("1")) {
                data.setComponent(id, new Navigation(new Point(0, 0), new Point(0, 0), List.of()));
            }
        }

        var system = new CreatureExperienceSystem(data, kwd, settings, creatures);
        var trace = new ArrayList<String>();
        var descriptions = new HashMap<Integer, String>();
        for (int tick = 1; tick <= ticks; tick++) {
            time[0] = (double) tick / TICKS_PER_SEC;
            system.processTick(1f / TICKS_PER_SEC);
            for (int i = 0; i < ids.size(); i++) {
                String description = describe(data, ids.get(i));
                if (!description.equals(descriptions.put(i, description))) {
                    trace.add(tick + " @" + i + "=" + description);
                }
            }
        }
        system.stop();
        return String.join(";", trace);
    }

    private static String describe(DefaultEntityData data, EntityId id) {
        var experience = data.getComponent(id, CreatureExperience.class);
        var creature = data.getComponent(id, CreatureComponent.class);
        var health = data.getComponent(id, Health.class);
        var gold = data.getComponent(id, Gold.class);
        var senses = data.getComponent(id, Senses.class);
        var threat = data.getComponent(id, Threat.class);
        var melee = data.getComponent(id, CreatureMeleeAttack.class);
        String hp = health == null ? "-" : health.health + "/" + health.maxHealth;
        String hear = senses == null ? "-" : Integer.toString(scaled(senses.distanceCanHear));
        return "L" + experience.level + "/e" + experience.experience + "/n" + experience.experienceToNextLevel
                + "/hp" + hp + "/h" + scaled(creature.height) + "/fear" + creature.fear + "/threat" + threat.threat
                + "/pay" + creature.pay + "/g" + gold.maxGold + "/r" + creature.researchPerTick
                + "/t" + experience.experiencePerTickTraining + "/m" + creature.manaGenPrayer
                + "/d" + creature.decomposeValue + "/dmg" + melee.damage + "/rc" + scaled(melee.rechargeTime)
                + "/hear" + hear;
    }

    private static int scaled(float value) {
        return Math.round(value * 1000f);
    }

    private static CreatureState state(String value) {
        return switch (value) {
            case "IDLE" -> CreatureState.IDLE;
            case "WORK" -> CreatureState.WORK;
            case "FIGHT" -> CreatureState.FIGHT;
            case "MELEE_ATTACK" -> CreatureState.MELEE_ATTACK;
            case "CAST_SPELL" -> CreatureState.CAST_SPELL;
            case "UNCONSCIOUS" -> CreatureState.UNCONSCIOUS;
            case "DEAD" -> CreatureState.DEAD;
            default -> throw new AssertionError(value);
        };
    }

    private static Map<Integer, Map<Variable.CreatureStats.StatType, Variable.CreatureStats>> levelStats(String field) {
        var result = new HashMap<Integer, Map<Variable.CreatureStats.StatType, Variable.CreatureStats>>();
        if (field.equals("-")) return result;
        for (String spec : field.split(";")) {
            String[] parts = spec.split(":");
            int level = Integer.parseInt(parts[0]);
            var stats = new HashMap<Variable.CreatureStats.StatType, Variable.CreatureStats>();
            for (var type : Variable.CreatureStats.StatType.values()) {
                var stat = new Variable.CreatureStats();
                stat.setStatId(type);
                stat.setValue(100);
                stat.setLevel(level);
                stats.put(type, stat);
            }
            for (String pair : parts[1].split(",")) {
                if (pair.isEmpty()) continue;
                String[] kv = pair.split("=");
                var types = Variable.CreatureStats.StatType.values();
                var type = java.util.Arrays.stream(types)
                        .filter(t -> t.name().equalsIgnoreCase(kv[0])
                                || statName(t).equals(kv[0]))
                        .findFirst().orElseThrow(() -> new AssertionError(kv[0]));
                stats.get(type).setValue(Integer.parseInt(kv[1]));
            }
            result.put(level, stats);
        }
        return result;
    }

    private static String statName(Variable.CreatureStats.StatType type) {
        return switch (type) {
            case HEIGHT_TILES -> "height";
            case HEALTH -> "hp";
            case FEAR -> "fear";
            case THREAT -> "threat";
            case MELEE_DAMAGE -> "melee";
            case PAY -> "pay";
            case MAX_GOLD_HELD -> "maxgold";
            case INITIAL_GOLD_HELD -> "initialgold";
            case HUNGER_FILL_CHICKENS -> "hunger";
            case MANA_GENERATED_BY_PRAYER_PER_SECOND -> "mana";
            case EXPERIENCE_POINTS_FOR_NEXT_LEVEL -> "next";
            case EXPERIENCE_POINTS_PER_SECOND -> "sec";
            case EXPERIENCE_POINTS_FROM_TRAINING_PER_SECOND -> "train";
            case RESEARCH_POINTS_PER_SECOND -> "research";
            case MANUFACTURE_POINTS_PER_SECOND -> "manufacture";
            case DECOMPOSE_VALUE -> "decompose";
            case TORTURE_TIME_TO_CONVERT_SECONDS -> "torture";
            case POSSESSION_MANA_COST_PER_SECOND -> "possess";
            case OWN_LAND_HEALTH_INCREASE_PER_SECOND -> "ownland";
            case DISTANCE_CAN_HEAR_TILES -> "hear";
            case MELEE_RECHARGE_TIME_SECONDS -> "recharge";
            default -> type.name().toLowerCase();
        };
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
        var flags = EnumSet.noneOf(Creature.CreatureFlag.class);
        if (intValue(values, "worker", 0) == 1) flags.add(Creature.CreatureFlag.IS_WORKER);
        if (intValue(values, "good", 0) == 1) flags.add(Creature.CreatureFlag.IS_GOOD);
        if (intValue(values, "evil", 0) == 1) flags.add(Creature.CreatureFlag.IS_EVIL);
        creature.setFlags(flags);
        creature.setFightStyle(Creature.FightStyle.NON_FIGHTER);
        creature.setMeleeAttackType(Creature.AttackType.MELEE_BLADE);
        creature.setMeleeDamage(intValue(values, "melee", 10));
        creature.setMeleeRange(1f);
        creature.setMeleeRecharge(floatValue(values, "recharge", 1f));
        creature.setSpells(List.of());
        creature.setHappyJobs(new Creature.JobPreference[0]);
        var attr = creature.getAttributes();
        attr.setWidth(0.75f);
        attr.setHeight(floatValue(values, "height", 0.75f));
        attr.setHp(intValue(values, "hp", 100));
        attr.setSpeed(floatValue(values, "speed", 2f));
        attr.setRunSpeed(floatValue(values, "run", 3f));
        attr.setDistanceCanSee(floatValue(values, "see", 8f));
        attr.setDistanceCanHear(floatValue(values, "hear", 8f));
        attr.setFear(intValue(values, "fear", 0));
        attr.setThreat(intValue(values, "threat", 0));
        attr.setExpForNextLevel(intValue(values, "expnext", 100));
        attr.setExpPerSecond(intValue(values, "expsec", 30));
        attr.setExpPerSecondTraining(intValue(values, "train", 150));
        attr.setResearchPerSecond(intValue(values, "research", 60));
        attr.setManufacturePerSecond(intValue(values, "manufacture", 60));
        attr.setDecomposeValue(intValue(values, "decompose", 10));
        attr.setPay(intValue(values, "pay", 10));
        attr.setMaxGoldHeld(intValue(values, "maxgold", 100));
        attr.setHungerFill((short) intValue(values, "hunger", 0));
        attr.setManaGenPrayer(intValue(values, "mana", 0));
        attr.setTortureTimeToConvert(floatValue(values, "torture", 2f));
        attr.setPossessionManaCost((short) intValue(values, "possess", 1));
        attr.setOwnLandHealthIncrease((short) intValue(values, "ownland", 0));
        return creature;
    }

    private static int intValue(Map<String, String> values, String key, int fallback) {
        return Integer.parseInt(values.getOrDefault(key, Integer.toString(fallback)));
    }

    private static float floatValue(Map<String, String> values, String key, float fallback) {
        return Float.parseFloat(values.getOrDefault(key, Float.toString(fallback)));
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
                short owner = c == '.' ? OWNER : (short) (c == ',' ? 4 : 0);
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
            case "getTerrain" -> rows[((IMapTileController) a[0]).getLocation().y]
                    .charAt(((IMapTileController) a[0]).getLocation().x) == '#' ? solid : land;
            case "getRoomControllerByCoordinates" -> null;
            case "getRoomControllers" -> List.<toniarts.openkeeper.game.controller.room.IRoomController>of();
            case "isSolid" -> {
                var at = (Point) a[0];
                yield rows[at.y].charAt(at.x) == '#';
            }
            case "getRoomController" -> null;
            case "getRoomsByFunction" -> List.of();
            case "isWater", "isLava", "isSelected", "isClaimableWall", "isClaimableTile",
                    "isRepairableWall", "isClaimableRoom" -> false;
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
