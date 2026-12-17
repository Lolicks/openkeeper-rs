package toniarts.openkeeper.tools.convert.map;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertSame;

/** Reference for crates/ok-assets/tests/liquid_terrain.rs, using no installed data. */
class LiquidTerrainParityTest {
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
    void bridgesKeepFirstLiquidObjectsDespiteTerrainOverrides(@TempDir Path root) throws IOException {
        var rows = Files.readAllLines(Path.of(System.getenv("GITHUB_WORKSPACE"),
                "crates/ok-assets/tests/fixtures/liquid_terrain.trace"));
        Path level = Files.write(root.resolve("level.kwd"), block(rows, "level", 25811));
        Files.write(root.resolve("map.kld"), block(rows, "map", 40));
        Files.write(root.resolve("base.kwd"), block(rows, "base", 3983));
        var kwd = KwdFile.load(root.toString() + File.separator, level);
        Terrain latest = kwd.getTerrain((short) 7);
        assertEquals(44, latest.getDamage());
        Terrain bridge = kwd.getTerrain((short) 8);
        Terrain water = kwd.getTerrainBridge(Tile.BridgeTerrainType.WATER, bridge);
        Terrain lava = kwd.getTerrainBridge(Tile.BridgeTerrainType.LAVA, bridge);
        assertSame(kwd.getMap().getWater(), water);
        assertSame(kwd.getMap().getLava(), lava);
        assertEquals(7, water.getTerrainId());
        assertEquals(7, lava.getTerrainId());
        assertEquals(11, water.getDamage());
        assertEquals(22, lava.getDamage());
        assertNull(kwd.getTerrainBridge(Tile.BridgeTerrainType.WATER, latest));
    }
}
