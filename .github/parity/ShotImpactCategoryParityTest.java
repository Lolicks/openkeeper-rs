package toniarts.openkeeper.tools.convert.map;

import java.lang.reflect.Proxy;
import java.util.EnumSet;
import java.util.List;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.event.GameEvent;
import toniarts.openkeeper.game.event.GameEvent.ThingFlag;
import toniarts.openkeeper.game.event.GameEventType;
import toniarts.openkeeper.game.sound.GameEventSounds;
import toniarts.openkeeper.utils.Point;
import static org.junit.jupiter.api.Assertions.assertEquals;

/** Same synthetic event dispatch cases as recoil_impact_uses_shot_bank_and_victim_material. */
class ShotImpactCategoryParityTest {
    private static Shot shot(String bank, boolean recoil) {
        Shot result = new Shot();
        result.setFlags(recoil ? EnumSet.of(Shot.ShotFlag.RECOIL) : EnumSet.noneOf(Shot.ShotFlag.class));
        result.setSoundCategory(bank);
        return result;
    }

    private static Creature victim(Material material) {
        Creature result = new Creature();
        result.setSoundCategory("VICTIM_BANK");
        result.setMaterial(material);
        return result;
    }

    @Test
    void recoilImpactUsesShotBankAndVictimMaterial() {
        IKwdFile kwd = (IKwdFile) Proxy.newProxyInstance(IKwdFile.class.getClassLoader(), new Class<?>[]{IKwdFile.class},
                (proxy, method, args) -> switch (method.getName()) {
                    case "getShotById" -> switch (((Number) args[0]).intValue()) {
                        case 1 -> shot("SHOT_BANK", true);
                        case 2 -> shot("", true);
                        case 3 -> shot("SHOT_BANK", false);
                        default -> null;
                    };
                    case "getCreature" -> switch (((Number) args[0]).intValue()) {
                        case 4 -> victim(Material.FLESH);
                        case 5 -> victim(Material.ROCK);
                        default -> null;
                    };
                    default -> null;
                });
        record Case(int shot, ThingFlag kind, int target, int sound) {}
        for (Case item : List.of(
                new Case(1, ThingFlag.CREATURE, 4, 0x114),
                new Case(1, ThingFlag.CREATURE, 5, 0x1BB),
                new Case(1, ThingFlag.CREATURE, 9, 0x1BB),
                new Case(2, ThingFlag.CREATURE, 4, -1),
                new Case(3, ThingFlag.CREATURE, 4, -1),
                new Case(1, ThingFlag.OBJECT, 4, -1))) {
            Point tile = new Point(0, 0);
            GameEvent event = new GameEvent(GameEventType.SHOT_HIT, ThingFlag.SHOT, item.shot(),
                    item.kind(), item.target(), null, tile);
            var expected = item.sound() < 0 ? List.of() : List.of(new GameEventSounds.Sound("SHOT_BANK", item.sound(), tile));
            assertEquals(expected, GameEventSounds.getSounds(event, kwd), item.toString());
        }
    }
}
