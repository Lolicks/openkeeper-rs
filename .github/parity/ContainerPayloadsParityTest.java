package toniarts.openkeeper.tools.convert.map;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.IOException;
import java.nio.BufferUnderflowException;
import java.nio.ByteBuffer;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.List;
import javax.imageio.ImageIO;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import toniarts.openkeeper.tools.convert.textures.enginetextures.EngineTexturesFile;
import toniarts.openkeeper.tools.convert.wad.WadFile;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

/** Shared byte cases with crates/ok-assets/tests/container_payloads.rs. */
class ContainerPayloadsParityTest {
    private static final String DIR = "Doc" + File.separator + "EngineTextures.dir";
    private static final String DAT = "Doc" + File.separator + "EngineTextures.dat";

    private static List<String> rows() throws IOException {
        return Files.readAllLines(Path.of(System.getenv("GITHUB_WORKSPACE"),
                "crates/ok-assets/tests/fixtures/container_payloads.trace"));
    }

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
        assertTrue(bytes.size() > 0, name);
        return bytes.toByteArray();
    }

    private static void comparePixels(EngineTexturesFile textures, String name, int width,
            byte[] palette, Path root) throws IOException {
        Path png = textures.extractFileData(name, root.toString(), true);
        var image = ImageIO.read(png.toFile());
        assertNotNull(image);
        assertEquals(width, image.getWidth());
        assertEquals(8, image.getHeight());
        int[] pixels = image.getRGB(0, 0, width, 8, null, 0, width);
        var argb = ByteBuffer.allocate(pixels.length * 4);
        for (int pixel : pixels) {
            argb.putInt(pixel);
        }
        byte[] expected = new byte[width * 8 * 4];
        for (int i = 0; i < pixels.length; i++) {
            System.arraycopy(palette, (i % width) / 8 * 4, expected, i * 4, 4);
        }
        assertArrayEquals(expected, argb.array(), name + " ARGB");
    }

    @Test
    void extractsWadPayloadsAndComparesTexturePixels(@TempDir Path root) throws IOException {
        var rows = rows();
        var wad = new WadFile(Files.write(root.resolve("sample.wad"), block(rows, "wad")));
        assertEquals(2, wad.getWadFileEntryCount());
        assertEquals(List.of(DIR, DAT), wad.getWadFileEntries());
        assertArrayEquals(block(rows, "dir"), wad.getFileData(DIR));
        assertArrayEquals(block(rows, "dat"), wad.getFileData(DAT));
        assertArrayEquals(block(rows, "dir"),
                Files.readAllBytes(wad.extractFileData(DIR, root.toString())));
        Path dat = wad.extractFileData(DAT, root.toString());
        assertArrayEquals(block(rows, "dat"), Files.readAllBytes(dat));
        var textures = new EngineTexturesFile(dat);
        assertEquals(2, textures.getFileCount());
        comparePixels(textures, "Z" + File.separator + "Leaf", 16, block(rows, "leaf_argb"), root);
        comparePixels(textures, "Plate", 8, block(rows, "plate_argb"), root);
    }

    @Test
    void rejectsTruncatedWadMemberAtRead(@TempDir Path root) throws IOException {
        byte[] bytes = block(rows(), "wad");
        Path path = Files.write(root.resolve("truncated.wad"), Arrays.copyOf(bytes, bytes.length - 1));
        var wad = new WadFile(path);
        var exception = assertThrows(RuntimeException.class, () -> wad.getFileData(DAT));
        assertNotNull(exception.getCause());
        assertInstanceOf(IOException.class, exception.getCause().getCause());
    }

    @Test
    void rejectsTruncatedTexturePayloadAtDecode(@TempDir Path root) throws IOException {
        var rows = rows();
        byte[] bytes = block(rows, "dat");
        Files.write(root.resolve("truncated.dir"), block(rows, "dir"));
        Path path = Files.write(root.resolve("truncated.dat"), Arrays.copyOf(bytes, bytes.length - 1));
        var textures = new EngineTexturesFile(path);
        assertThrows(BufferUnderflowException.class,
                () -> textures.extractFileData("Plate", root.toString(), true));
    }
}
