package toniarts.openkeeper.tools.convert.map;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import toniarts.openkeeper.tools.convert.textures.enginetextures.EngineTexturesFile;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

/** Reference for crates/ok-assets/tests/engine_texture_entries.rs. */
class EngineTextureEntriesParityTest {
    private static byte[] block(List<String> rows, String name) {
        var bytes = new ByteArrayOutputStream();
        for (String row : rows) {
            if (row.startsWith(name + " ")) {
                String[] fields = row.split(" +");
                assertEquals(bytes.size(), Integer.parseInt(fields[1]));
                for (int i = 2; i < fields.length; i++) {
                    bytes.write(Integer.parseInt(fields[i], 16));
                }
            }
        }
        return bytes.toByteArray();
    }

    @Test
    void separatorAliasesKeepTheLastExactKey(@TempDir Path root) throws IOException {
        var rows = Files.readAllLines(Path.of(System.getenv("GITHUB_WORKSPACE"),
                "crates/ok-assets/tests/fixtures/engine_texture_entries.trace"));
        Files.write(root.resolve("EngineTextures.dir"), block(rows, "dir"));
        var textures = new EngineTexturesFile(Files.write(root.resolve("EngineTextures.dat"), block(rows, "dat")));
        String upper = "A" + File.separator + "TileMM0";
        String lower = "A" + File.separator + "tileMM0";
        assertEquals(4, textures.getFileCount());
        var names = new HashSet<String>();
        textures.forEach(names::add);
        assertEquals(Set.of(upper, lower, "Island", "Tail"), names);
        var exact = textures.getEntry(upper);
        assertEquals(24, exact.getResX());
        assertEquals(8, exact.getResY());
        assertEquals(8, exact.getSize());
        assertEquals(7, exact.getsResX());
        assertEquals(8, exact.getsResY());
        assertTrue(exact.isAlphaFlag());
        assertEquals(16, textures.getEntry(lower).getResX());
    }
}
