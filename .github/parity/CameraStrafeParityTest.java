package toniarts.openkeeper.tools.convert.map;

import com.jme3.math.Vector2f;
import com.jme3.math.Vector3f;
import com.jme3.renderer.Camera;
import java.lang.reflect.Method;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.view.PlayerCamera;

import static org.junit.jupiter.api.Assertions.assertEquals;

class CameraStrafeParityTest {
    @Test
    void rolledMapCameraStrafesWithoutChangingHeight() throws ReflectiveOperationException {
        // Invoke the real (protected) analog movement entry point with no game assets.
        Method move = PlayerCamera.class.getDeclaredMethod("move", float.class, float.class);
        move.setAccessible(true);
        for (float[] row : new float[][] {
                {5, 14, 12.4f}, {-5, 6, 7.6f}, {30, 20, 20}, {-30, 0, 0}}) {
            Thing.Camera mode = new Thing.Camera();
            mode.setPosition(0, 0, 1);
            mode.setLensValue(2);
            mode.setZoomValue(9);
            Camera lens = new Camera(800, 600);
            PlayerCamera camera = new PlayerCamera(lens, mode);
            camera.setLimit(new Vector2f(20, 20));
            lens.setAxes(new Vector3f(.8f, .36f, .48f),
                    new Vector3f(-.6f, .48f, .64f), new Vector3f(0, -.8f, .6f));
            lens.setLocation(new Vector3f(10, 9, 4));
            move.invoke(camera, row[0], 0f);
            assertEquals(9f, camera.getHeight(), 1e-4f);
            Vector2f look = camera.getLookAtPoint();
            assertEquals(row[1], look.x, 1e-4f);
            assertEquals(row[2], look.y, 1e-4f);
        }
    }
}
