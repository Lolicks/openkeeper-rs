package toniarts.openkeeper.tools.convert.map;

import com.jme3.math.Vector2f;
import com.simsilica.es.base.DefaultEntityData;
import java.lang.reflect.Proxy;
import java.util.EnumSet;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;
import toniarts.openkeeper.game.component.CreatureHunger;
import toniarts.openkeeper.game.controller.CreaturesController;
import toniarts.openkeeper.game.controller.ICreaturesController.SpawnType;
import toniarts.openkeeper.game.controller.IGameTimer;
import toniarts.openkeeper.game.controller.creature.CreatureController;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

/** Mirrors the Rust spawn-hunger boundary case; neither controller under test is mocked. */
class SpawnHungerBoundaryParityTest {
    @Test
    void hungerCountsFromEachCreaturesOwnSpawnTime() {
        var def = new Creature();
        def.setCreatureId((short) 1);
        def.setFlags(EnumSet.noneOf(Creature.CreatureFlag.class));
        def.setFightStyle(Creature.FightStyle.NON_FIGHTER);
        def.setMeleeAttackType(Creature.AttackType.MELEE_BLADE);
        def.setSpells(List.of());
        def.getAttributes().setHp(100);
        def.getAttributes().setHungerFill((short) 2);
        def.getAttributes().setHungerRate(30f);

        var level = new GameLevel();
        level.setTicksPerSec(30);
        var kwd = (IKwdFile) Proxy.newProxyInstance(IKwdFile.class.getClassLoader(),
                new Class<?>[]{IKwdFile.class}, (p, m, a) -> switch (m.getName()) {
                    case "getThings" -> List.of();
                    case "getCreature" -> def;
                    case "getImp" -> new Creature();
                    case "getCreatureStats" -> null;
                    case "getGameLevel" -> level;
                    default -> throw new AssertionError(m.getName());
                });
        var data = new DefaultEntityData();
        double[] clock = {0.0};
        IGameTimer timer = () -> clock[0];
        var factory = new CreaturesController(kwd, data, Map.of(), timer, null, null, null);
        var start = factory.spawnCreature((short) 1, (short) 3, 1, new Vector2f(3, 3), SpawnType.PLACE);
        var placed = new CreatureController(start, data, def, null, null, timer, Map.of(),
                factory, null, null, null, null, null, null);
        assertEquals(0.0, data.getComponent(start, CreatureHunger.class).lastEatTime);

        clock[0] = 120.0;
        var late = factory.spawnCreature((short) 1, (short) 3, 1, new Vector2f(8, 2), SpawnType.ENTRANCE);
        var recruit = new CreatureController(late, data, def, null, null, timer, Map.of(),
                factory, null, null, null, null, null, null);
        assertTrue(placed.isHungry());
        assertEquals(8, data.getComponent(start, CreatureHunger.class).amountNeeded);
        assertFalse(recruit.isHungry());
        assertEquals(120.0, data.getComponent(late, CreatureHunger.class).lastEatTime);
        clock[0] = 149.0;
        assertFalse(recruit.isHungry());
        clock[0] = 150.0;
        assertTrue(recruit.isHungry());
        var hunger = data.getComponent(late, CreatureHunger.class);
        assertEquals(150.0, hunger.lastEatTime);
        assertEquals(2, hunger.amountNeeded);
    }
}
