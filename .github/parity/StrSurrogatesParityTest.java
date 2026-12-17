package toniarts.openkeeper.tools.convert.map;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HexFormat;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import toniarts.openkeeper.tools.convert.str.StrFile;

import static org.junit.jupiter.api.Assertions.assertEquals;

/** Public Java reader, with the same BFMU/BFST bytes as the Rust STR regression. */
class StrSurrogatesParityTest {
    private static String entry(Path root, String chunks) throws IOException {
        byte[] bytes = HexFormat.of().parseHex("42465354000000000100000004000000" + chunks + "00000000");
        Path str = Files.write(root.resolve("synthetic.str"), bytes);
        return new StrFile(str).getEntries().get(0);
    }

    @Test
    void preservesSupplementaryCharacterWithinAndAcrossChunks(@TempDir Path root) throws IOException {
        Files.write(root.resolve("MBToUni.dat"), HexFormat.of().parseHex("42464D55FC0001003DD809DC"));
        assertEquals("\uD83D\uDC09", entry(root, "0102000001020000"));
        // Pad the one-byte string chunks to four bytes and insert an empty one.
        String high = "0101000001000000", low = "0101000002000000";
        assertEquals("\uD83D\uDC09", entry(root, high + "01000000" + low));
        // Java can expose the two raw UTF-16 units; they are not a scalar pair here.
        assertEquals("\uD83D%1\uDC09", entry(root, high + "02000000" + low));
    }
}
