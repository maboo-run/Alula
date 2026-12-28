package demo.store;

import demo.model.Order;
import java.util.List;
import org.apache.ibatis.annotations.Mapper;
import org.apache.ibatis.annotations.Param;
import org.apache.ibatis.annotations.Select;

@Mapper
public interface OrderMapper {
    /** 同一买家最近的订单，可用 {@link OrderMapper#findById(long)} 再查详情。 */
    List<Order> recent(@Param("buyer") long buyer, @Param("limit") int limit);

    Order findById(@Param("id") long id);

    int markPaid(@Param("id") long id);

    @Select("SELECT count(*) FROM purchases WHERE state = 'PAID'")
    int paidCount();
}
