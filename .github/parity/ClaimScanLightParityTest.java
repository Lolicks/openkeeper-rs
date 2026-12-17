package toniarts.openkeeper.tools.convert.map;

import com.simsilica.es.EntityData;
import com.simsilica.es.EntityId;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.EnumMap;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.Main;
import toniarts.openkeeper.common.RoomInstance;
import toniarts.openkeeper.game.component.Owner;
import toniarts.openkeeper.game.data.Keeper;
import toniarts.openkeeper.game.map.IMapTileInformation;
import toniarts.openkeeper.game.map.MapData;
import toniarts.openkeeper.tools.convert.map.Terrain.TerrainFlag;
import toniarts.openkeeper.tools.convert.map.Variable.MiscVariable;
import toniarts.openkeeper.tools.convert.map.Variable.MiscVariable.MiscType;
import toniarts.openkeeper.utils.Color;
import toniarts.openkeeper.utils.Point;
import toniarts.openkeeper.view.fogofwar.IFogOfWarInformation;
import toniarts.openkeeper.view.lighting.LightRules;
import toniarts.openkeeper.view.lighting.LightSource;
import toniarts.openkeeper.view.lighting.SceneLights;
import toniarts.openkeeper.view.map.MapViewController;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

class ClaimScanLightParityTest {
    private static <T> T fixture(Class<T> type, InvocationHandler handler) {
        return type.cast(Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[]{type}, handler));
    }

    private static Terrain terrain(int id, long mask, int gold, float height) {
        var flags = EnumSet.noneOf(TerrainFlag.class);
        for (var flag : TerrainFlag.values()) {
            if ((mask & flag.getFlagValue()) != 0) flags.add(flag);
        }
        Terrain terrain = new Terrain();
        terrain.setTerrainId((short) id);
        terrain.setFlags(flags);
        terrain.setGoldValue(gold);
        terrain.setLightHeight(height);
        terrain.setTerrainLight(new Color(11, 22, 33));
        return terrain;
    }

    private static MiscVariable variable(MiscType type, int raw) {
        var variable = new MiscVariable();
        variable.setVariableId(type);
        variable.setValue(raw);
        return variable;
    }

    private static Light slab(int red, int green, int blue) {
        var light = new Light();
        light.setmKPos(0, 0, 0);
        light.setRadius(1f);
        light.setColor(red, green, blue, 255);
        light.setFlags(EnumSet.noneOf(Light.LightFlag.class));
        return light;
    }

    // Use the pinned controller and fog gate directly, without loading models or a level.
    private static List<LightSource> lights(String[] row, boolean testSlab) throws Exception {
        var real = terrain(Integer.parseInt(row[1]), Long.parseLong(row[2], 16),
                Integer.parseInt(row[3]), 1.5f);
        var terrains = new HashMap<Short, Terrain>();
        terrains.put(real.getTerrainId(), real);
        terrains.put((short) 1, terrain(1, 0x10000001, 0, 0.5f));
        if (!row[4].equals("absent")) {
            terrains.put((short) 38, terrain(38, row[4].equals("lit") ? 0x10000000 : 0, 0, 2.5f));
        }
        short owner = testSlab ? Short.parseShort(row[7]) : 2;
        if (testSlab) {
            real.setSlabLight(slab(71, 0, 0));
            terrains.get((short) 1).setSlabLight(slab(0, 0, 103));
            if (row[4].equals("lit")) {
                terrains.get((short) 38).setSlabLight(slab(0, 89, 0));
            }
        }
        var vars = new EnumMap<MiscType, MiscVariable>(MiscType.class);
        vars.put(MiscType.CLAIM_SCAN_LIGHT_RED, variable(MiscType.CLAIM_SCAN_LIGHT_RED, 121));
        vars.put(MiscType.CLAIM_SCAN_LIGHT_GREEN, variable(MiscType.CLAIM_SCAN_LIGHT_GREEN, 102));
        vars.put(MiscType.CLAIM_SCAN_LIGHT_BLUE, variable(MiscType.CLAIM_SCAN_LIGHT_BLUE, 108));
        var kwd = fixture(IKwdFile.class, (proxy, method, args) -> switch (method.getName()) {
            case "getVariables" -> vars;
            case "getTerrain" -> terrains.get(args[0]);
            case "getTerrainList" -> terrains.values();
            default -> throw new AssertionError(method);
        });
        if (testSlab) {
            // The proxy must describe a tile the pinned loader would actually produce.
            var raw = new Tile();
            raw.setTerrainId(real.getTerrainId());
            raw.setPlayerId(owner);
            var entities = new DefaultEntityData();
            var id = entities.createEntity();
            var assign = MapData.class.getDeclaredMethod("setupTerrainOwner", IKwdFile.class, Tile.class,
                    EntityData.class, EntityId.class, Map.class);
            assign.setAccessible(true);
            assign.invoke(null, kwd, raw, entities, id, Map.of(owner, new Keeper(false, owner)));
            assertEquals(owner, entities.getComponent(id, Owner.class).ownerId, row[0]);
        }
        var tile = fixture(IMapTileInformation.class, (proxy, method, args) -> switch (method.getName()) {
            case "getLocation" -> new Point(0, 0);
            case "getOwnerId" -> owner;
            case "getTerrainId" -> real.getTerrainId();
            default -> throw new AssertionError(method);
        });
        boolean explored = row[5].equals("1"), perceived = row[6].equals("1");
        var fog = fixture(IFogOfWarInformation.class, (proxy, method, args) -> switch (method.getName()) {
            case "isExplored" -> explored;
            case "isPerceived" -> perceived;
            case "isVisible" -> explored || (perceived && real.getFlags().contains(TerrainFlag.REVEAL_THROUGH_FOG_OF_WAR));
            default -> throw new AssertionError(method);
        });
        var view = new MapViewController(null, kwd, null, fog, (short) 3, false, false) {
            @Override protected void updateProgress(float progress) {}
        };
        var resolve = MapViewController.class.getDeclaredMethod("getTerrain", IMapTileInformation.class);
        resolve.setAccessible(true);
        var mesh = (Terrain) resolve.invoke(view, tile);
        assertFalse(mesh.getFlags().contains(TerrainFlag.ROOM), "fixture needs a non-room mesh");
        if (testSlab) {
            var add = MapViewController.class.getDeclaredMethod("handleSlabLight",
                    Point.class, Terrain.class, short.class);
            add.setAccessible(true);
            add.invoke(view, tile.getLocation(), mesh, owner);
        } else {
            var add = MapViewController.class.getDeclaredMethod("handleTerrainLight",
                    IMapTileInformation.class, Terrain.class, boolean.class, RoomInstance.class);
            add.setAccessible(true);
            add.invoke(view, tile, mesh, false, null);
        }

        var sources = LightRules.class.getDeclaredMethod("activeSources");
        sources.setAccessible(true);
        var scene = new SceneLights();
        scene.setFogOfWar(fog);
        var hidden = SceneLights.class.getDeclaredMethod("hiddenByFog", LightSource.class);
        hidden.setAccessible(true);
        var visible = new ArrayList<LightSource>();
        for (Object item : (List<?>) sources.invoke(view.getLightRules())) {
            var light = (LightSource) item;
            if (!(boolean) hidden.invoke(scene, light)) visible.add(light);
        }
        return visible;
    }

    @Test
    void matchesSlabFogTrace() throws Exception {
        var trace = Path.of(System.getenv("OPENKEEPER_TILE_PICKER_TRACE")).resolveSibling("slab_fog.trace");
        int count = 0;
        for (String line : Files.readAllLines(trace)) {
            if (line.isBlank() || line.startsWith("#")) continue;
            String[] row = line.split(" ");
            var lights = lights(row, true);
            count++;
            if (row[8].equals("-")) {
                assertTrue(lights.isEmpty(), line);
                continue;
            }
            assertEquals(1, lights.size(), line);
            var light = lights.get(0);
            assertEquals(LightSource.Kind.SLAB, light.getKind(), line);
            assertEquals(Integer.parseInt(row[8]), light.getRed(), line);
            assertEquals(Integer.parseInt(row[9]), light.getGreen(), line);
            assertEquals(Integer.parseInt(row[10]), light.getBlue(), line);
            assertEquals(1f, light.getIntensity(), line);
            assertEquals(1f, light.getRadius(), line);
        }
        assertTrue(count >= 8);
    }

    @Test
    void matchesClaimScanLightTrace() throws Exception {
        var trace = Path.of(System.getenv("OPENKEEPER_TILE_PICKER_TRACE")).resolveSibling("claim_scan_light.trace");
        var settings = Main.getUserSettings().getAppSettings();
        boolean oldGamma = settings.isGammaCorrection();
        int count = 0;
        try {
            for (String line : Files.readAllLines(trace)) {
                if (line.isBlank() || line.startsWith("#")) continue;
                String[] row = line.split(" ");
                settings.setGammaCorrection(row[7].equals("1"));
                var lights = lights(row, false);
                count++;
                if (row[8].equals("-")) {
                    assertTrue(lights.isEmpty(), line);
                    continue;
                }
                assertEquals(1, lights.size(), line);
                var light = lights.get(0);
                assertEquals(Integer.parseInt(row[8]), light.getRed(), line);
                assertEquals(Integer.parseInt(row[9]), light.getGreen(), line);
                assertEquals(Integer.parseInt(row[10]), light.getBlue(), line);
                assertEquals(Float.parseFloat(row[11]), light.getPosition().y, line);
                assertEquals(row[12].equals("1"), light.yieldsToTorches(), line);
                assertEquals(0.4f, light.getIntensity(), line);
                assertEquals(1.125f, light.getRadius(), line);
            }
            assertTrue(count >= 14);
        } finally {
            settings.setGammaCorrection(oldGamma);
        }
    }
}
