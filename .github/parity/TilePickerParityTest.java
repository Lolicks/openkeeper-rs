package toniarts.openkeeper.tools.convert.map;

import com.jme3.math.Vector3f;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Set;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.view.selection.TilePicker;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;

class TilePickerParityTest {
    @Test
    void matchesPickingTrace() throws Exception {
        for (String line : Files.readAllLines(Path.of(System.getenv("OPENKEEPER_TILE_PICKER_TRACE")))) {
            String[] field = line.split(" ");
            var blocks = Set.of(field[2].split(";"));
            var pick = TilePicker.pick(vector(field[0]), vector(field[1]),
                    p -> blocks.contains(p.x + "," + p.y));
            if (field[3].equals("-")) {
                assertNull(pick, line);
            } else {
                assertNotNull(pick, line);
                assertEquals(field[3], pick.tile().x + "," + pick.tile().y, line);
                var position = field[4].split(",");
                assertEquals(Float.parseFloat(position[0]), pick.position().x, 0.00001f, line);
                assertEquals(Float.parseFloat(position[1]), pick.position().y, 0.00001f, line);
            }
        }
    }

    private static Vector3f vector(String text) {
        String[] values = text.split(",");
        return new Vector3f(Float.parseFloat(values[0]), Float.parseFloat(values[1]), Float.parseFloat(values[2]));
    }
}
