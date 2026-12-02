package toniarts.openkeeper.tools.convert.map;

import com.badlogic.gdx.ai.fsm.StateMachine;
import com.badlogic.gdx.ai.msg.Telegram;
import com.jme3.math.FastMath;
import com.simsilica.es.EntityId;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.component.CreatureAi;
import toniarts.openkeeper.game.component.CreatureComponent;
import toniarts.openkeeper.game.component.CreatureMood;
import toniarts.openkeeper.game.component.Position;
import toniarts.openkeeper.game.component.TaskComponent;
import toniarts.openkeeper.game.controller.ICreaturesController;
import toniarts.openkeeper.game.controller.IGameTimer;
import toniarts.openkeeper.game.controller.IMapController;
import toniarts.openkeeper.game.controller.creature.CreatureController;
import toniarts.openkeeper.game.controller.creature.CreatureState;
import toniarts.openkeeper.game.controller.creature.ICreatureController;
import toniarts.openkeeper.game.controller.room.IRoomController;
import toniarts.openkeeper.game.logic.CreatureDisturbanceSystem;
import toniarts.openkeeper.game.task.TaskType;
import toniarts.openkeeper.utils.Point;
import toniarts.openkeeper.utils.WorldUtils;

import static org.junit.jupiter.api.Assertions.assertEquals;

/**
 * The original disturbance system on a synthetic room: creatures standing about in a Library or a
 * Training Room anger the researchers and trainees at work, and an annoyed worker turns to the
 * nearest one and tells it off. The telling off is then updated by the real TELLING_OFF state and
 * timed by the real CreatureController.isStateTimeExceeded(), with the MELEE_ATTACK animation.
 * Fields: name|room (6 Library, 7 Training Room, - none)|times,seconds|creatures, each
 * owner,x,y,task,started,state,worker,other,noWork,stateStart|angerNoWork,unhappyThreshold,
 * meleeFrames,meleeFps|expected.
 */
class DisturbanceParityTest {
    private static final short WARLOCK = 5;

    @Test
    void matchesDisturbanceTrace() throws Exception {
        var differences = new ArrayList<String>();
        for (var line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_DISTURBANCE_TRACE")))) {
            if (line.isBlank() || line.startsWith("#")) continue;
            var fields = line.split("\\|", -1);
            String actual = replay(fields);
            if (!actual.equals(fields[5])) differences.add(fields[0] + " | " + actual);
        }
        assertEquals(List.of(), differences, "Disturbance trace mismatches (Java transitions)");
    }

    private static String replay(String[] fields) {
        var data = new DefaultEntityData();
        double[] time = {0};
        IGameTimer timer = () -> time[0];
        short roomId = fields[1].equals("-") ? 0 : Short.parseShort(fields[1]);
        String[] values = fields[4].split(",");
        int angerNoWork = Integer.parseInt(values[0]);
        int unhappyThreshold = Integer.parseInt(values[1]);
        int frames = Integer.parseInt(values[2]);
        int fps = Integer.parseInt(values[3]);

        var warlock = new Creature();
        warlock.setCreatureId(WARLOCK);
        warlock.getAttributes().setAngerNoWork((short) angerNoWork);
        warlock.getAttributes().setUnhappyThreshold((short) unhappyThreshold);
        var melee = new ArtResource();
        melee.setData(ArtResource.KEY_FRAMES, frames);
        melee.setData(ArtResource.KEY_FPS, fps);
        warlock.setAnimation(Creature.AnimationType.MELEE_ATTACK, melee);
        IKwdFile kwdFile = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getCreature" -> warlock;
            default -> throw new UnsupportedOperationException(m.getName());
        });

        var room = new Room();
        room.setRoomId(roomId);
        IRoomController roomController = roomId == 0 ? null : proxy(IRoomController.class, (p, m, a) -> switch (m.getName()) {
            case "getRoom" -> room;
            default -> throw new UnsupportedOperationException(m.getName());
        });
        IMapController mapController = proxy(IMapController.class, (p, m, a) -> switch (m.getName()) {
            case "getRoomControllerByCoordinates" -> roomController;
            default -> throw new UnsupportedOperationException(m.getName());
        });

        var states = new HashMap<EntityId, MockStateMachine>();
        var controllers = new HashMap<EntityId, CreatureController>();
        ICreaturesController creatures = proxy(ICreaturesController.class, (p, m, a) -> switch (m.getName()) {
            case "createController" -> {
                var id = (EntityId) a[0];
                yield proxy(ICreatureController.class, (cp, cm, ca) -> switch (cm.getName()) {
                    case "getStateMachine" -> states.computeIfAbsent(id, key -> new MockStateMachine(null));
                    default -> throw new UnsupportedOperationException(cm.getName());
                });
            }
            default -> throw new UnsupportedOperationException(m.getName());
        });

        var ids = new ArrayList<EntityId>();
        var initial = new ArrayList<CreatureState>();
        for (String spec : fields[3].split(";")) {
            String[] parts = spec.split(",");
            int x = Integer.parseInt(parts[1]);
            int y = Integer.parseInt(parts[2]);
            TaskType task = parts[3].equals("-") ? null : TaskType.valueOf(parts[3]);
            boolean started = parts[4].equals("1");
            CreatureState state = CreatureState.valueOf(parts[5]);
            boolean worker = parts[6].equals("1");
            int other = Integer.parseInt(parts[7]);
            int noWork = Integer.parseInt(parts[8]);
            double stateStart = Double.parseDouble(parts[9]);

            EntityId id = data.createEntity();
            var component = new CreatureComponent();
            component.creatureId = WARLOCK;
            component.worker = worker;
            data.setComponents(id, component, new CreatureMood(0, 0, 0, noWork, 0, other),
                    new Position(0, WorldUtils.pointToVector3f(x, y)));
            if (task != null) {
                data.setComponent(id, new TaskComponent(1, null, new Point(x, y), task, 0, started));
            }
            // The controller's own machine only has to be in TELLING_OFF for isStateTimeExceeded()
            var controller = new CreatureController(id, data, warlock, null, null, timer, Map.of(),
                    null, null, null, null, null, null, null);
            controller.getStateMachine().changeState(CreatureState.TELLING_OFF);
            data.setComponent(id, new CreatureAi(stateStart, state, WARLOCK));
            controllers.put(id, controller);
            ids.add(id);
            initial.add(state);
        }

        var system = new CreatureDisturbanceSystem(data, kwdFile, mapController, creatures, timer);
        String[] times = fields[2].split(",");
        var trace = new ArrayList<String>();
        var descriptions = new HashMap<EntityId, String>();
        for (int step = 0; step < times.length; step++) {
            double now = Double.parseDouble(times[step]);
            float tpf = (float) (now - time[0]);
            time[0] = now;
            system.processTick(tpf);

            // GameLoopManager: CreatureAiSystem after the disturbance system
            for (int i = 0; i < ids.size(); i++) {
                EntityId id = ids.get(i);
                MockStateMachine machine = states.get(id);
                CreatureState state = machine == null ? initial.get(i) : machine.getCurrentState();
                if (state != CreatureState.TELLING_OFF) continue;
                if (machine == null) {
                    machine = new MockStateMachine(state);
                    states.put(id, machine);
                }
                final MockStateMachine updateMachine = machine;
                CreatureState.TELLING_OFF.update(proxy(ICreatureController.class, (p, m, a) -> switch (m.getName()) {
                    case "isStateTimeExceeded" -> controllers.get(id).isStateTimeExceeded();
                    case "getStateMachine" -> updateMachine;
                    default -> throw new UnsupportedOperationException(m.getName());
                }));
            }

            // CreatureController.processTick writes CreatureAi at the end of the turn
            for (int i = 0; i < ids.size(); i++) {
                EntityId id = ids.get(i);
                MockStateMachine machine = states.get(id);
                CreatureState state = machine == null ? initial.get(i) : machine.getCurrentState();
                var ai = data.getComponent(id, CreatureAi.class);
                if (ai.getCreatureState() != state) {
                    data.setComponent(id, new CreatureAi(now, state, WARLOCK));
                }
                var mood = data.getComponent(id, CreatureMood.class);
                var position = data.getComponent(id, Position.class);
                String description = state + "," + mood.noWork + "," + mood.other + ","
                        + String.format(Locale.ROOT, "%.4f", position.rotation);
                if (!description.equals(descriptions.put(id, description))) {
                    trace.add((step + 1) + " @" + i + "=" + description);
                }
            }
        }
        return String.join(";", trace);
    }

    /** A state machine that only records the current state, without entering IDLE or WORK. */
    private static final class MockStateMachine implements StateMachine<ICreatureController, CreatureState> {
        private CreatureState state;

        MockStateMachine(CreatureState state) {
            this.state = state;
        }

        @Override
        public void update() {
        }

        @Override
        public void changeState(CreatureState newState) {
            state = newState;
        }

        @Override
        public boolean revertToPreviousState() {
            return false;
        }

        @Override
        public void setInitialState(CreatureState state) {
            this.state = state;
        }

        @Override
        public void setGlobalState(CreatureState state) {
        }

        @Override
        public CreatureState getCurrentState() {
            return state;
        }

        @Override
        public CreatureState getGlobalState() {
            return null;
        }

        @Override
        public CreatureState getPreviousState() {
            return null;
        }

        @Override
        public boolean isInState(CreatureState state) {
            return this.state == state;
        }

        @Override
        public boolean handleMessage(Telegram telegram) {
            return false;
        }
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
