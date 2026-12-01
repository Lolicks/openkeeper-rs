package toniarts.openkeeper.tools.convert.map;

import com.jme3.math.Vector3f;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Proxy;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.List;
import java.util.Locale;
import java.util.Random;
import java.util.Set;
import toniarts.openkeeper.game.component.CreatureAi;
import toniarts.openkeeper.game.component.CreatureExperience;
import toniarts.openkeeper.game.component.Navigation;
import toniarts.openkeeper.game.component.Owner;
import toniarts.openkeeper.game.component.Position;
import toniarts.openkeeper.game.component.Spellbook;
import toniarts.openkeeper.game.component.Stored;
import toniarts.openkeeper.game.component.TaskComponent;
import toniarts.openkeeper.game.component.Unconscious;
import toniarts.openkeeper.game.controller.GameController;
import toniarts.openkeeper.game.controller.GameTimeController;
import toniarts.openkeeper.game.controller.creature.CreatureController;
import toniarts.openkeeper.game.controller.room.AbstractRoomController.ObjectType;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.data.ResearchableEntity;
import toniarts.openkeeper.game.data.ResearchableType;
import toniarts.openkeeper.game.logic.IEntityPositionLookup;
import toniarts.openkeeper.game.logic.MovementSystem;
import toniarts.openkeeper.game.logic.PlayerSpellbookSystem;
import toniarts.openkeeper.game.logic.PositionSystem;
import toniarts.openkeeper.game.navigation.INavigationService;
import toniarts.openkeeper.game.navigation.NavigationService;
import toniarts.openkeeper.game.state.session.PlayerService;
import toniarts.openkeeper.game.task.ITaskManager;
import toniarts.openkeeper.utils.Point;
import toniarts.openkeeper.utils.Utils;

/** Replay the research slice with actual KWD placements and no injected points. */
public final class InstalledResearchProbe {
    public static void main(String[] args) {
        if (args.length != 5) {
            throw new IllegalArgumentException("<DK2 root> <level.kwd> <player> <seconds> <seed>");
        }
        short owner = Short.parseShort(args[2]);
        int seconds = Integer.parseInt(args[3]);
        long seed = Long.parseLong(args[4]);
        if (seconds < 1 || seconds > 3600) throw new IllegalArgumentException("Invalid duration");
        var kwd = KwdFile.load(args[0], Path.of(args[1]));
        var data = new DefaultEntityData();
        try {
            replay(kwd, data, owner, seconds, seed);
        } finally {
            data.close();
        }
    }

    private static void replay(IKwdFile kwd, DefaultEntityData data, short owner, int seconds, long seed) {
        var settings = kwd.getVariables();
        var client = proxy(PlayerService.class, (p, m, a) -> m.getName().equals("isInTransition") ? false : null);
        var game = new GameController(kwd, List.of(), data, settings, client);
        var level = game.getLevelInfo();
        var keeper = level.getPlayer(owner);
        if (keeper == null || owner < Player.KEEPER1_ID) throw new IllegalArgumentException("No keeper " + owner);
        var world = game.getGameWorldController();
        var map = world.getMapController();
        var creatures = world.getCreaturesController();
        var objects = world.getObjectsController();
        var positions = (PositionSystem) game.getEntityLookupService();
        var navigation = (NavigationService) game.getNavigationService();
        var timer = (GameTimeController) game.getGameTimer();

        // Do not run campaign triggers, creature spawning, demand systems or other jobs.
        // The original task, path and door lookup, book storage, and movement are unchanged.
        var noWander = proxy(INavigationService.class, (p, m, a) ->
                m.getName().equals("findRandomAccessibleTile") ? null : m.invoke(navigation, a));
        var noSensing = proxy(IEntityPositionLookup.class, (p, m, a) ->
                m.getName().equals("getSensedEntities") ? Set.of() : m.invoke(positions, a));
        var tasks = game.getTaskManager();
        var researchOnly = proxy(ITaskManager.class, (p, m, a) -> switch (m.getName()) {
            case "assignTask", "isTaskAvailable" -> a[1] == Creature.JobType.RESEARCH && (boolean) m.invoke(tasks, a);
            case "assignClosestRoomTask", "assignGoldToTreasuryTask", "assignObjectiveTask", "assignSleepTask",
                 "assignEatTask", "assignCollectWinningsTask", "assignCollectPayTask" -> false;
            default -> m.invoke(tasks, a);
        });
        var researchers = data.findEntities(null, CreatureAi.class, Owner.class, Position.class).stream().sorted()
                .filter(id -> data.getComponent(id, Owner.class).ownerId >= Player.KEEPER1_ID
                        && data.getComponent(id, Unconscious.class) == null)
                .filter(id -> prefersResearch(kwd.getCreature(data.getComponent(id, CreatureAi.class).creatureId)))
                .map(id -> new CreatureController(id, data, kwd.getCreature(data.getComponent(id, CreatureAi.class).creatureId),
                        noWander, researchOnly, timer, settings, creatures, noSensing, map, level, objects,
                        world.getShotsController(), game.getGameEventService())).toList();
        var observed = researchers.stream().filter(c -> c.getOwnerId() == owner).toList();
        if (observed.isEmpty()) throw new IllegalArgumentException("No placed researchers for " + owner);
        int hz = kwd.getGameLevel().getTicksPerSec();
        if (hz <= 0) throw new IllegalArgumentException("Invalid level tick rate");
        int capacity = map.getRoomsByFunction(ObjectType.SPELL_BOOK, owner).stream()
                .filter(room -> !room.isDestroyed())
                .mapToInt(room -> room.getObjectControl(ObjectType.SPELL_BOOK).getMaxCapacity()).sum();
        System.out.printf("replay owner=%d hz=%d capacity=%d%n", owner, hz, capacity);
        for (int i = 0; i < observed.size(); i++) {
            var c = observed.get(i);
            var xp = data.getComponent(c.getEntityId(), CreatureExperience.class);
            System.out.printf(Locale.ROOT, "replay start %d id=%d level=%d rate=%d pos=%s%n",
                    i + 1, c.getCreature().getId(), xp.level, c.getResearchPerTick(), plane(c.getPosition()));
        }

        ((Random) Utils.getRandom()).setSeed(seed);
        var books = new PlayerSpellbookSystem(data, kwd, game.getPlayerControllers().values());
        var movement = new MovementSystem(data, map);
        try {
            float tpf = 1f / hz;
            long steering = 0;
            for (int tick = 1; tick <= seconds * hz; tick++) {
                books.processTick(tpf);
                timer.processTick(tpf);
                positions.processTick(tpf);
                navigation.processTick(tpf);
                researchers.forEach(c -> c.processTick(tpf));
                var jobs = observed.stream().map(c -> researcherState(data, c)).toList();
                var target = keeper.getCurrentResearch();
                var progress = target == null ? "-" : target.getResearchableType() + ":" + target.getId() + "@" + target.getResearch();
                System.out.printf("replay tick=%d jobs=[%s] target=%s books=[%s]%n", tick, String.join(";", jobs),
                        progress, storedBooks(data, keeper));
                while (steering * hz < (long) tick * 60) {
                    movement.processTick(1f / 60);
                    steering++;
                }
            }
        } finally {
            movement.stop();
            books.stop();
            game.stop();
        }
    }

    private static boolean prefersResearch(Creature def) {
        return !def.getFlags().contains(Creature.CreatureFlag.IS_WORKER) && def.getHappyJobs() != null
                && Arrays.stream(def.getHappyJobs()).anyMatch(pref -> pref.getJobType() == Creature.JobType.RESEARCH);
    }

    private static String researcherState(DefaultEntityData data, CreatureController c) {
        String position = plane(c.getPosition());
        var task = c.getAssignedTask();
        if (task == null) return position + ":-";
        var state = data.getComponent(c.getEntityId(), TaskComponent.class);
        String furniture = point(task.getTaskLocation());
        if (!state.taskStarted && data.getComponent(c.getEntityId(), Navigation.class) == null) {
            return position + ":" + furniture;
        }
        var exact = task.getWorkPosition(c);
        return String.format(Locale.ROOT, "%s:%s@%.4f,%.4f>%s:%s", position, furniture, exact.x, exact.y,
                point(task.getFaceLocation()), state.taskStarted ? "work" : "walk");
    }

    private static String storedBooks(DefaultEntityData data, Keeper keeper) {
        var books = data.findEntities(null, Spellbook.class, Stored.class, Owner.class, Position.class).stream()
                .filter(id -> data.getComponent(id, Owner.class).ownerId == keeper.getId()
                        && data.getComponent(id, Stored.class).objectType == ObjectType.SPELL_BOOK)
                .map(id -> {
                    var book = data.getComponent(id, Spellbook.class);
                    var pos = data.getComponent(id, Position.class).position;
                    var state = available(keeper, book.type).stream().filter(item -> item.getId() == book.typeId)
                            .map(item -> item.isDiscovered() + "/" + item.isUpgraded()).findFirst().orElse("?");
                    return String.format(Locale.ROOT, "%s:%d:%s@%.4f,%.4f,%.4f", book.type, book.typeId, state, pos.x, pos.y, pos.z);
                }).sorted().toList();
        return String.join(";", books);
    }

    private static List<ResearchableEntity> available(Keeper keeper, ResearchableType kind) {
        return switch (kind) {
            case SPELL -> keeper.getAvailableSpells();
            case ROOM -> keeper.getAvailableRooms();
            case DOOR -> keeper.getAvailableDoors();
            case TRAP -> keeper.getAvailableTraps();
        };
    }

    private static String plane(Vector3f pos) {
        return String.format(Locale.ROOT, "%.4f,%.4f", pos.x, pos.z);
    }

    private static String point(Point p) {
        return p.x + "," + p.y;
    }

    private static <T> T proxy(Class<T> type, InvocationHandler handler) {
        return type.cast(Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[]{type}, (p, m, a) -> {
            try {
                return handler.invoke(p, m, a);
            } catch (InvocationTargetException e) {
                throw e.getCause();
            }
        }));
    }
}
