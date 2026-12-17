package toniarts.openkeeper.tools.convert.map;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.lang.reflect.Proxy;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Map;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.controller.GameController;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.trigger.TriggerControl;
import toniarts.openkeeper.tools.convert.ResourceChunkReader;

/** Trace the reference KWD word reader, real opcode dispatch and countdown helper. */
class SetTimeLimitSignedParityTest {
    @Test
    void setTimeLimitUsesTheSignedWordBeforeTheNextCountdownTick() throws Exception {
        var trace = Path.of(System.getenv("OPENKEEPER_LAIR_TRACE")).resolveSibling("set_time_limit_signed.trace");
        var countdown = GameController.class.getDeclaredMethod("advanceTimeLimit", float.class, float.class);
        countdown.setAccessible(true);
        int cases = 0;
        for (String row : Files.readAllLines(trace)) {
            if (row.isBlank() || row.startsWith("#")) continue;
            String[] fields = row.split("\\s+");
            assertEquals(3, fields.length, row);
            int word = Integer.parseUnsignedInt(fields[0], 16);
            var bytes = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(word).flip();
            var action = new TriggerAction(null);
            action.setId(2);
            action.setType(TriggerAction.ActionType.SET_TIME_LIMIT);
            action.setUserData("timerId", (short) 16);
            action.setUserData("value", new ResourceChunkReader(bytes).readUnsignedInteger());
            var kwd = (IKwdFile) Proxy.newProxyInstance(IKwdFile.class.getClassLoader(),
                    new Class<?>[]{IKwdFile.class}, (p, m, a) -> {
                        if (m.getName().equals("getTriggers")) return Map.of(2, action);
                        throw new AssertionError(m.getName());
                    });
            Float[] observed = {null};
            var info = (ILevelInfo) Proxy.newProxyInstance(ILevelInfo.class.getClassLoader(),
                    new Class<?>[]{ILevelInfo.class}, (p, m, a) -> switch (m.getName()) {
                        case "getLevelData" -> kwd;
                        case "setTimeLimit" -> {
                            observed[0] = (Float) a[0];
                            yield null;
                        }
                        default -> throw new AssertionError(m.getName());
                    });
            var control = new TriggerControl(null, info, null, null, null, 2);
            control.update(0f);
            assertEquals(Integer.parseUnsignedInt(fields[1], 16),
                    Float.floatToRawIntBits(observed[0]), row);
            float next = (float) countdown.invoke(null, observed[0], .25f);
            assertEquals(Integer.parseUnsignedInt(fields[2], 16),
                    Float.floatToRawIntBits(next), row);
            cases++;
        }
        assertEquals(5, cases);
    }
}
