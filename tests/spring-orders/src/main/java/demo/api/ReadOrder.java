package demo.api;

import java.lang.annotation.*;
import org.springframework.web.bind.annotation.*;

@Target(ElementType.METHOD)
@Retention(RetentionPolicy.RUNTIME)
@RequestMapping(method = RequestMethod.GET, value = "/{id}")
public @interface ReadOrder {}
