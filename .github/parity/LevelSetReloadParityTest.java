package toniarts.openkeeper.tools.convert.map;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.List;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertThrows;

/** Reference for crates/ok-assets/tests/level_set_reload.rs. No game files required. */
class LevelSetReloadParityTest {
    private static byte[] block(List<String> rows, String name, int size) {
        byte[] bytes = new byte[size];
        for (String row : rows) {
            if (row.startsWith(name + " ")) {
                String[] fields = row.split(" +");
                int offset = Integer.parseInt(fields[1]);
                for (int i = 2; i < fields.length; i++) {
                    bytes[offset++] = (byte) Integer.parseInt(fields[i]);
                }
            }
        }
        return bytes;
    }

    @Test
    void failedLoadCanRetryAndSuccessfulLoadIsNotReplayed(@TempDir Path root) throws IOException {
        var rows = Files.readAllLines(Path.of(System.getenv("GITHUB_WORKSPACE"),
                "crates/ok-assets/tests/fixtures/level_set_reload.trace"));
        Path level = Files.write(root.resolve("level.kwd"), block(rows, "level", 25883));
        Path map = Files.write(root.resolve("map.kld"), block(rows, "map", 40));
        Path base = Files.createFile(root.resolve("base.kwd"));
        IKwdMap kwd = KwdFile.loadInfo(root.toString() + File.separator, level);

        var failure = assertThrows(RuntimeException.class, kwd::load);
        assertInstanceOf(IOException.class, failure.getCause());
        byte[] door = block(rows, "door", 84);
        Path doors = Files.write(root.resolve("doors.kld"), door);
        Files.write(doors, door, StandardOpenOption.APPEND);
        assertEquals(2, kwd.load().getThings(Thing.Door.class).size());
        assertEquals(2, kwd.load().getThings(Thing.Door.class).size());

        Files.delete(doors);
        Files.delete(base);
        Files.delete(map);
        Files.delete(level);
        assertEquals(2, kwd.load().getThings(Thing.Door.class).size());
    }
}
