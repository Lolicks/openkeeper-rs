package toniarts.openkeeper.tools.convert.map;

import com.jme3.math.Vector2f;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.controller.ILevelInfo;
import toniarts.openkeeper.game.controller.MapController;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.event.GameEventService;
import toniarts.openkeeper.utils.Point;

import static org.junit.jupiter.api.Assertions.assertEquals;

class TileSelectionParityTest {
    @Test
    void matchesSelectionTrace() throws Exception {
        var gameMap = new GameMap(4, 2);
        short[] ids = {1, 2, 3, 4, 4, 1, 1, 4};
        for (int y = 0; y < 2; y++) {
            for (int x = 0; x < 4; x++) {
                var tile = new Tile();
                tile.setTerrainId(ids[y * 4 + x]);
                tile.setPlayerId((short) 3);
                gameMap.setTile(x, y, tile);
            }
        }
        var terrains = Map.of(
                (short) 1, terrain(1, Terrain.TerrainFlag.SOLID, Terrain.TerrainFlag.TAGGABLE),
                (short) 2, terrain(2, Terrain.TerrainFlag.SOLID),
                (short) 3, terrain(3, Terrain.TerrainFlag.OWNABLE, Terrain.TerrainFlag.TAGGABLE),
                (short) 4, terrain(4));
        var kwd = proxy(IKwdFile.class, (p, m, a) -> switch (m.getName()) {
            case "getMap" -> gameMap;
            case "getTerrain" -> terrains.get(((Number) a[0]).shortValue());
            case "getThings" -> List.of();
            default -> throw new UnsupportedOperationException(m.getName());
        });
        var players = Map.of((short) 3, new Keeper(false, (short) 3), (short) 4, new Keeper(false, (short) 4));
        var level = proxy(ILevelInfo.class, (p, m, a) -> switch (m.getName()) {
            case "getPlayers" -> players;
            default -> throw new UnsupportedOperationException(m.getName());
        });
        var map = new MapController(kwd, null, Map.of(), () -> 0, new DefaultEntityData(), level,
                proxy(GameEventService.class, (p, m, a) -> null), p -> {});
        for (String line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_TILE_SELECTION_TRACE")))) {
            String[] f = line.split(" ");
            switch (f[0]) {
                case "tag", "clear" -> map.selectTiles(new Vector2f(n(f, 2), n(f, 3)),
                        new Vector2f(n(f, 4), n(f, 5)), f[0].equals("tag"), (short) n(f, 1));
                case "owner" -> map.getMapData().getTile(n(f, 2), n(f, 3)).setOwnerId((short) n(f, 1));
                case "destroy" -> map.applyTerrainDamage(new Point(n(f, 1), n(f, 2)), 8);
                default -> throw new IllegalArgumentException(line);
            }
            assertEquals(f[f.length - 1], selected(map, (short) 3) + "|" + selected(map, (short) 4), line);
        }
    }

    static <T> T proxy(Class<T> type, InvocationHandler handler) {
        return type.cast(Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[]{type}, handler));
    }

    static Terrain terrain(int id, Terrain.TerrainFlag... flags) {
        var terrain = new Terrain();
        var set = EnumSet.noneOf(Terrain.TerrainFlag.class);
        set.addAll(List.of(flags));
        terrain.setTerrainId((short) id);
        terrain.setFlags(set);
        terrain.setStartingHealth(8);
        terrain.setMaxHealth(8);
        terrain.setDestroyedTypeTerrainId((short) 4);
        return terrain;
    }

    private static String selected(MapController map, short owner) {
        var result = new ArrayList<String>();
        for (int x = 0; x < map.getMapData().getWidth(); x++) {
            for (int y = 0; y < map.getMapData().getHeight(); y++) {
                if (map.isSelected(new Point(x, y), owner)) result.add(x + "," + y);
            }
        }
        return result.isEmpty() ? "-" : String.join(";", result);
    }

    private static int n(String[] field, int index) {
        return Integer.parseInt(field[index]);
    }
}
